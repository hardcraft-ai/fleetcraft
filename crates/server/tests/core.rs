// SPDX-License-Identifier: Apache-2.0
//! The core against a real PostgreSQL. Runs when `FLEETCRAFT_TEST_DB` names a database in which schemas can be made
//! (`postgresql://user@host/fleetcraft_test`); each test makes a schema of its own and drops it. Skipped otherwise.
use axum::{body::Body, http::Request, Router};
use chrono::{DateTime, Duration, Utc};
use fleetcraft_server::{app::App, auth::*, change, connect, ingest, rest};
use fleetcraft_sim::{Config, Fault, Sim, HOUR, MINUTE};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};
use tower::ServiceExt;

const START: i64 = 1_800_000_000_000;

struct Bench {
    app: App,
    web: Router,
    clock: Arc<AtomicI64>,
    schema: String,
    admin: String,
    root: i64,
}

impl Bench {
    async fn new(name: &str) -> Option<Self> {
        let Ok(url) = std::env::var("FLEETCRAFT_TEST_DB") else {
            eprintln!("skipped: FLEETCRAFT_TEST_DB names no database to test in");
            return None;
        };
        let schema = format!("t_{name}_{}", std::process::id());
        let db = connect(&url, &schema).await.unwrap();
        let clock = Arc::new(AtomicI64::new(START));
        let app = App::open(db, tick(&clock)).await.unwrap();
        let root = sqlx::query_scalar("select id from area where parent_id is null").fetch_one(&app.db).await.unwrap();
        let mut b = Self { web: rest::router(app.clone()), app, clock, schema, admin: String::new(), root };
        b.admin = b.token("administrator", root).await;
        Some(b)
    }

    async fn token(&self, role: &str, area: i64) -> String {
        let me = Caller { name: "test".into(), role: Role::Administrator, area: self.root };
        let new = change::NewToken { name: role.into(), role: Role::parse(role).unwrap(), area: Some(area), days: Some(30) };
        change::token(&self.app, &me, new).await.unwrap()["token"].as_str().unwrap().into()
    }

    async fn ask(&self, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let mut r = Request::builder().method(method).uri(path).header("content-type", "application/json");
        if !token.is_empty() {
            r = r.header("authorization", format!("Bearer {token}"));
        }
        let body = if method == "GET" { Body::empty() } else { Body::from(body.to_string()) };
        let answer = self.web.clone().oneshot(r.body(body).unwrap()).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Value {
        let (status, v) = self.ask(&self.admin, "GET", &format!("/api/v1{path}"), Value::Null).await;
        assert_eq!(status, 200, "{path}: {v}");
        v
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let (status, v) = self.ask(&self.admin, "POST", &format!("/api/v1{path}"), body).await;
        assert_eq!(status, 200, "{path}: {v}");
        v
    }

    async fn types(&self) {
        self.post("/device-types", json!({ "id": "hub", "name": "Hub", "hub": true, "interval_s": 60 })).await;
        self.post("/device-types", json!({ "id": "sensor", "name": "Sensor", "sensor": true, "interval_s": 600 })).await;
    }

    async fn installed(&self, id: &str, kind: &str, area: i64) -> i64 {
        self.post("/devices", json!({ "id": id, "type": kind })).await;
        let place = self.post("/places", json!({ "area": area, "name": format!("place of {id}") })).await["id"].as_i64().unwrap();
        self.post(&format!("/places/{place}/install"), json!({ "device": id })).await;
        place
    }

    fn pass(&self, time: Duration) -> DateTime<Utc> {
        self.clock.fetch_add(time.num_milliseconds(), Ordering::SeqCst);
        self.app.now()
    }

    fn ms(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    async fn end(self) {
        let drop = format!("drop schema {} cascade", self.schema);
        sqlx::raw_sql(sqlx::AssertSqlSafe(drop)).execute(&self.app.db).await.unwrap();
    }
}

fn tick(clock: &Arc<AtomicI64>) -> fleetcraft_server::app::Clock {
    let clock = clock.clone();
    Arc::new(move || DateTime::from_timestamp_millis(clock.load(Ordering::SeqCst)).unwrap())
}

#[tokio::test]
async fn rights_follow_the_role_and_the_area() {
    let Some(b) = Bench::new("rights").await else { return };
    b.types().await;
    let north = b.post("/areas", json!({ "parent": b.root, "name": "North", "site": true })).await["id"].as_i64().unwrap();
    let south = b.post("/areas", json!({ "parent": b.root, "name": "South", "site": true })).await["id"].as_i64().unwrap();
    let place = b.installed("s-north", "sensor", north).await;
    b.installed("s-south", "sensor", south).await;

    assert_eq!(b.ask("", "GET", "/api/v1/overview", Value::Null).await.0, 401);
    assert_eq!(b.ask("fct_wrong", "GET", "/api/v1/overview", Value::Null).await.0, 401);

    let viewer = b.token("viewer", south).await;
    let seen = b.ask(&viewer, "GET", "/api/v1/devices", Value::Null).await.1;
    assert_eq!(seen["devices"].as_array().unwrap().len(), 1);
    assert_eq!(seen["devices"][0]["id"], "s-south");
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/devices/s-north", Value::Null).await.0, 404);
    assert_eq!(b.ask(&viewer, "GET", &format!("/api/v1/places/{place}/measurements"), Value::Null).await.0, 404);
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/devices?area=1", Value::Null).await.1["devices"].as_array().unwrap().len(), 1);
    assert_eq!(b.ask(&viewer, "POST", "/api/v1/places", json!({ "area": south, "name": "x" })).await.0, 403);
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/audit", Value::Null).await.0, 403);

    let installer = b.token("installer", south).await;
    assert_eq!(b.ask(&installer, "POST", "/api/v1/places", json!({ "area": south, "name": "x" })).await.0, 200);
    assert_eq!(b.ask(&installer, "POST", "/api/v1/places", json!({ "area": north, "name": "x" })).await.0, 404);
    assert_eq!(b.ask(&installer, "POST", "/api/v1/devices/s-north/life", json!({ "life": "retired" })).await.0, 404);
    assert_eq!(b.ask(&installer, "POST", "/api/v1/tokens", json!({ "name": "x", "role": "viewer" })).await.0, 403);

    let local = b.token("administrator", south).await;
    let more = json!({ "name": "x", "role": "viewer", "area": b.root });
    assert_eq!(b.ask(&local, "POST", "/api/v1/tokens", more).await.0, 404);
    assert_eq!(b.ask(&local, "POST", "/api/v1/tokens/1/revoke", Value::Null).await.0, 404);
    assert_eq!(b.ask(&b.admin, "GET", "/api/v1/me", Value::Null).await.0, 200);

    let adapter = b.token("adapter", b.root).await;
    assert_eq!(b.ask(&adapter, "GET", "/api/v1/overview", Value::Null).await.0, 403);
    assert_eq!(b.ask(&b.admin, "POST", "/api/v1/events", json!([])).await.0, 403);

    b.pass(Duration::days(31));
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/overview", Value::Null).await.0, 401);
    b.end().await;
}

#[tokio::test]
async fn curve_of_a_place_goes_on_over_a_swap() {
    let Some(b) = Bench::new("swap").await else { return };
    b.types().await;
    let adapter = b.token("adapter", b.root).await;
    let place = b.installed("old", "sensor", b.root).await;
    b.post("/devices", json!({ "id": "new", "type": "sensor" })).await;
    let send = |device: &'static str, value: f64| {
        let e = json!([{ "kind": "measurement", "device": device, "t": b.ms(), "quantity": "temperature", "value": value, "unit": "C" }]);
        b.ask(&adapter, "POST", "/api/v1/events", e)
    };
    b.pass(Duration::minutes(1));
    assert_eq!(send("old", 20.0).await.1["stored"], 1);
    assert_eq!(send("new", 99.0).await.1["unknown_devices"], json!(["new"]));

    b.pass(Duration::minutes(1));
    let install = format!("/api/v1/places/{place}/install");
    assert_eq!(b.ask(&b.admin, "POST", &install, json!({ "device": "new" })).await.0, 409);
    let swapped = b.post(&format!("/places/{place}/install"), json!({ "device": "new", "old_goes_to": "in_repair" })).await;
    assert_eq!(swapped["removed"], "old");
    b.pass(Duration::minutes(1));
    assert_eq!(send("new", 21.0).await.1["stored"], 1);

    let curve = b.get(&format!("/places/{place}/measurements?quantity=temperature")).await;
    let points: Vec<_> = curve["measurements"].as_array().unwrap().iter().map(|m| (m["device"].clone(), m["value"].clone())).collect();
    assert_eq!(points, [(json!("new"), json!(21.0)), (json!("old"), json!(20.0))]);
    let old = b.get("/devices/old").await;
    assert_eq!(old["life"], "in_repair");
    assert_eq!(old["connection"], Value::Null);
    assert!(old["placements"][0]["until"].is_string());

    // From repair straight to a place is not possible, by way of stock it is.
    let second = b.post("/places", json!({ "area": b.root, "name": "second" })).await["id"].as_i64().unwrap();
    let install = format!("/api/v1/places/{second}/install");
    assert_eq!(b.ask(&b.admin, "POST", &install, json!({ "device": "old" })).await.0, 409);
    b.post("/devices/old/life", json!({ "life": "in_stock" })).await;
    assert_eq!(b.ask(&b.admin, "POST", &install, json!({ "device": "old" })).await.0, 200);
    b.end().await;
}

#[tokio::test]
async fn events_can_be_sent_again_and_bad_ones_do_not_stop_the_rest() {
    let Some(b) = Bench::new("events").await else { return };
    b.types().await;
    b.installed("h", "hub", b.root).await;
    b.installed("s", "sensor", b.root).await;
    let adapter = b.token("adapter", b.root).await;
    let heard = |device: &str, hub: &str, t: i64| json!({ "kind": "heard", "device": device, "hub": hub, "t": t, "rssi": -80 });
    let batch = json!([heard("s", "h", START), heard("nobody", "h", START), heard("s", "s", START), heard("s", "h", START + 3_600_000)]);
    let first = b.ask(&adapter, "POST", "/api/v1/events", batch.clone()).await.1;
    assert_eq!(first, json!({ "stored": 2, "repeated": 0, "wrong_time": 1, "unknown_devices": ["nobody", "s"] }));
    assert_eq!(b.ask(&adapter, "POST", "/api/v1/events", batch).await.1["repeated"], 2);
    let wrong = b.ask(&adapter, "POST", "/api/v1/events", json!([{ "kind": "nonsense" }])).await;
    assert_eq!(wrong.0, 422);
    assert!(wrong.1["error"].is_string());

    ingest::check(&b.app).await.unwrap();
    let s = b.get("/devices/s").await;
    assert_eq!((&s["life"], &s["connection"], &s["main_hub"]), (&json!("in_use"), &json!("online"), &json!("h")));
    assert_eq!(b.get("/devices/h").await["silent_without_it"], json!(["s"]));
    b.end().await;
}

#[tokio::test]
async fn audit_log_tells_what_happened_and_cannot_be_changed() {
    let Some(b) = Bench::new("audit").await else { return };
    b.types().await;
    b.installed("s", "sensor", b.root).await;
    let log = b.get("/audit").await;
    let last = &log["audit"][0];
    assert_eq!((&last["action"], &last["object"]), (&json!("installed"), &json!("device s")));
    assert_eq!(last["before"], json!({ "life": "in_stock" }));
    assert!(last["who"].as_str().unwrap().starts_with("administrator (token"));
    assert!(!log.to_string().contains("fct_"));
    for change in ["update audit set who = 'nobody'", "delete from audit", "truncate audit"] {
        assert!(sqlx::raw_sql(change).execute(&b.app.db).await.is_err(), "{change}");
    }
    b.end().await;
}

#[tokio::test]
async fn ai_can_ask_over_mcp_and_only_ask() {
    let Some(b) = Bench::new("mcp").await else { return };
    b.types().await;
    b.installed("s", "sensor", b.root).await;
    let viewer = b.token("viewer", b.root).await;
    let rpc = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    assert_eq!(b.ask("", "POST", "/mcp", rpc("ping", json!({}))).await.0, 401);
    let hello = b.ask(&viewer, "POST", "/mcp", rpc("initialize", json!({ "protocolVersion": "2025-06-18" }))).await.1;
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(b.ask(&viewer, "POST", "/mcp", note).await.0, 202);
    let tools = b.ask(&viewer, "POST", "/mcp", rpc("tools/list", json!({}))).await.1;
    let tools = tools["result"]["tools"].as_array().unwrap().clone();
    assert!(tools.iter().all(|t| t["annotations"]["readOnlyHint"] == true));
    for t in &tools {
        let name = t["name"].as_str().unwrap();
        let args = match name {
            "device" => json!({ "id": "s" }),
            "measurements" => json!({ "place": 1 }),
            _ => json!({}),
        };
        let r = b.ask(&viewer, "POST", "/mcp", rpc("tools/call", json!({ "name": name, "arguments": args }))).await.1;
        assert!(r["result"]["structuredContent"].is_object() && r["result"]["isError"].is_null(), "{name}: {r}");
    }
    let find = json!({ "name": "find_devices", "arguments": { "connection": "waiting" } });
    let found = b.ask(&viewer, "POST", "/mcp", rpc("tools/call", find)).await.1;
    assert_eq!(found["result"]["structuredContent"]["devices"][0]["id"], "s");
    let none = b.ask(&viewer, "POST", "/mcp", rpc("tools/call", json!({ "name": "retire", "arguments": {} }))).await.1;
    assert_eq!(none["error"]["code"], -32602);
    b.end().await;
}

/// The simulated fleet through the whole server, which is also stopped for half an hour on the way.
#[tokio::test]
async fn broken_day_of_a_fleet_gives_the_right_alarms() {
    let Some(mut b) = Bench::new("day").await else { return };
    let faults = vec![
        Fault::Uplink { site: 0, from: HOUR, to: 2 * HOUR },
        Fault::SensorDies { sensor: 3, at: 3 * HOUR },
    ];
    let config = Config { sites: 1, hubs_per_site: 2, sensors_per_site: 8, loss: 0.0, ..Config::default() };
    let mut sim = Sim::new(config, faults);
    b.types().await;
    let site = b.post("/areas", json!({ "parent": b.root, "name": "Site", "site": true })).await["id"].as_i64().unwrap();
    for h in 0..2 {
        b.installed(sim.hub_id(h), "hub", site).await;
    }
    for s in 0..8 {
        b.installed(sim.sensor_id(s), "sensor", site).await;
    }
    let adapter = Caller { name: "adapter".into(), role: Role::Adapter, area: b.root };
    let mut waiting = Vec::new();
    for minute in (0..=5 * 60).step_by(2) {
        let now = minute as u64 * MINUTE;
        b.clock.store(START + now as i64, Ordering::SeqCst);
        waiting.extend(sim.run_until(now).into_iter().map(|a| shifted(a.event)));
        if (150..180).contains(&minute) {
            continue; // The server is down, the adapter keeps the events.
        }
        if minute == 180 {
            b.app = App::open(b.app.db.clone(), tick(&b.clock)).await.unwrap();
            b.web = rest::router(b.app.clone());
        }
        ingest::events(&b.app, &adapter, std::mem::take(&mut waiting)).await.unwrap();
        ingest::check(&b.app).await.unwrap();
        if minute == 148 {
            b.app.snapshot().await.unwrap();
        }
    }
    let all = b.get("/alarms?ended=true").await;
    let all: Vec<_> = all["alarms"].as_array().unwrap().iter().rev().collect();
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!((&all[0]["kind"], &all[0]["silenced_sensors"]), (&json!("site_offline"), &json!(8)));
    assert!(all[0]["ended"].is_string());
    assert_eq!((&all[1]["kind"], all[1]["object"].as_str()), (&json!("sensor_offline"), Some(sim.sensor_id(3))));
    let seen = b.get("/overview").await;
    assert_eq!(seen["hubs"], json!({ "online": 2 }));
    assert_eq!(seen["sensors"], json!({ "offline": 1, "online": 7 }));

    let id = all[1]["id"].as_i64().unwrap();
    b.post(&format!("/alarms/{id}/acknowledge"), Value::Null).await;
    assert_eq!(b.get("/overview").await["alarms"], json!({ "active": 1, "not_acknowledged": 0 }));
    assert_eq!(b.ask(&b.admin, "POST", &format!("/api/v1/alarms/{id}/acknowledge"), Value::Null).await.0, 409);
    b.end().await;
}

fn shifted(mut e: fleetcraft_model::Event) -> fleetcraft_model::Event {
    use fleetcraft_model::Event::*;
    match &mut e {
        Heard { t, .. } | Measurement { t, .. } | Status { t, .. } | Reply { t, .. } => *t += START as u64,
    }
    e
}
