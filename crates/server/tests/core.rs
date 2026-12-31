// SPDX-License-Identifier: Apache-2.0
//! The core against a real PostgreSQL. Runs when `FLEETCRAFT_TEST_DB` names a database in which schemas can be made
//! (`postgresql://user@host/fleetcraft_test`); each test makes a schema of its own and drops it. Skipped otherwise.
use axum::{body::Body, http::Request, Router};
use chrono::{DateTime, Duration, Utc};
use fleetcraft_server::{app::App, auth::*, battery, change, connect, ingest, rest};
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
            "device" | "device_metrics" => json!({ "id": "s" }),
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

    // Every transmission counts once, although the server crashed after a snapshot and read the rest again.
    b.app.snapshot().await.unwrap();
    let count = |sql: &'static str| sqlx::query_scalar::<_, i64>(sql).fetch_one(&b.app.db);
    let heard = count("select sum(heard)::bigint from sensor_day").await.unwrap();
    assert_eq!(heard, count("select count(*) from event where kind = 'status' and device_id like 'sensor%'").await.unwrap());
    b.app.snapshot().await.unwrap();
    assert_eq!(heard, count("select sum(heard)::bigint from sensor_day").await.unwrap());
    let m = b.get("/metrics?days=1").await;
    // Dead for two hours of five, at a transmission every ten minutes. The others lost nothing.
    assert_eq!(m["sensors"]["counted"], 0, "too few transmissions to judge a link: {m}");
    let dead = b.get(&format!("/devices/{}/metrics?days=1", sim.sensor_id(3))).await;
    assert!((11..=13).contains(&dead["sensor"]["lost"].as_i64().unwrap()), "{dead}");
    assert_eq!(dead["alarms"], json!([{ "kind": "sensor_offline", "times": 1 }]));
    let well = b.get(&format!("/devices/{}/metrics?days=1", sim.sensor_id(0))).await;
    assert_eq!(well["sensor"]["lost"], 0, "{well}");
    let hub = b.get(&format!("/devices/{}/metrics?days=1", sim.hub_id(0))).await;
    assert_eq!(hub["hub"]["breaks"], 1, "{hub}");
    assert_eq!(m["alarms"]["by_kind"], json!({ "sensor_offline": 1, "site_offline": 1 }));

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

/// Two weeks of counts written straight into the tables, with one of each fault among healthy ones.
#[tokio::test]
async fn findings_name_the_device_and_the_reason() {
    let Some(b) = Bench::new("findings").await else { return };
    b.types().await;
    let north = b.post("/areas", json!({ "parent": b.root, "name": "North", "site": true })).await["id"].as_i64().unwrap();
    let south = b.post("/areas", json!({ "parent": b.root, "name": "South", "site": true })).await["id"].as_i64().unwrap();
    for h in ["deaf", "good", "shaky"] {
        b.installed(h, "hub", north).await;
    }
    for s in ["fine-1", "fine-2", "fine-3", "poor", "worse"] {
        b.installed(s, "sensor", north).await;
    }
    b.installed("other", "sensor", south).await;
    let today = b.app.now().date_naive();
    for back in 0..28i32 {
        let day = today - Duration::days(back.into());
        let lately = back < 3;
        for s in ["fine-1", "fine-2", "fine-3", "poor", "worse", "other"] {
            let lost = match s {
                "poor" => 40,
                "worse" if lately => 30,
                _ => 1i64,
            };
            sqlx::query("insert into sensor_day values ($1, $2, $3, $4, 0, 1, 1)")
                .bind(s).bind(day).bind(144 - lost).bind(lost).execute(&b.app.db).await.unwrap();
            for (hub, share) in [("good", 1.0), ("deaf", if lately { 0.2 } else { 0.9 })] {
                sqlx::query("insert into link_day values ($1, $2, $3, $4, 0, 0)")
                    .bind(s).bind(hub).bind(day).bind(((144 - lost) as f64 * share) as i64).execute(&b.app.db).await.unwrap();
            }
        }
        for (hub, down) in [("good", 0i64), ("deaf", 0), ("shaky", 3_600_000)] {
            sqlx::query("insert into hub_day values ($1, $2, $3, $4, $5)")
                .bind(hub).bind(day).bind(86_400_000 - down).bind(down).bind(i64::from(down > 0)).execute(&b.app.db).await.unwrap();
        }
    }
    let f = b.get("/findings").await;
    let seen: Vec<_> = f["findings"].as_array().unwrap().iter().map(|x| (x["finding"].as_str().unwrap(), x["device"].as_str().unwrap())).collect();
    assert_eq!(seen, [("hub_hears_worse", "deaf"), ("unsteady_hub", "shaky"), ("getting_worse", "worse"), ("poor_link", "poor")], "{f}");

    let m = b.get("/metrics?days=14").await;
    assert_eq!(m["sensors"]["counted"], 6);
    assert_eq!(m["sensors"]["share_below_90_percent"], 0.1667);
    assert!(m["sensors"]["delivery_before"].as_f64() > m["sensors"]["delivery"].as_f64(), "{m}");

    // Another area sees its own sensor, but not the names of hubs elsewhere.
    let viewer = b.token("viewer", south).await;
    let mine = b.ask(&viewer, "GET", "/api/v1/devices/other/metrics", Value::Null).await.1;
    assert_eq!((mine["sensor"]["by_day"].as_array().unwrap().len(), &mine["sensor"]["hubs"]), (28, &json!([])));
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/devices/poor/metrics", Value::Null).await.0, 404);
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/findings", Value::Null).await.1["count"], 0);
    assert_eq!(b.ask(&viewer, "GET", "/api/v1/metrics?area=1", Value::Null).await.1["sensors"]["counted"], 1);

    let page = Request::builder().uri("/metrics").header("authorization", format!("Bearer {viewer}")).body(Body::empty()).unwrap();
    let page = axum::body::to_bytes(b.web.clone().oneshot(page).await.unwrap().into_body(), usize::MAX).await.unwrap();
    let page = String::from_utf8(page.to_vec()).unwrap();
    assert!(page.contains("fleetcraft_devices{role=\"sensor\",state=\"waiting\"} 1\n") && page.contains("fleetcraft_delivery_ratio_7d 0.99"), "{page}");
    assert_eq!(b.ask("", "GET", "/metrics", Value::Null).await.0, 401);
    b.end().await;
}

#[tokio::test]
async fn tables_of_the_first_version_are_brought_up_to_date() {
    let Ok(url) = std::env::var("FLEETCRAFT_TEST_DB") else { return };
    let schema = format!("t_upgrade_{}", std::process::id());
    let db = connect(&url, &schema).await.unwrap();
    sqlx::raw_sql(include_str!("../src/schema.sql")).execute(&db).await.unwrap();
    sqlx::raw_sql("insert into area (parent_id, name) select id, 'kept' from area").execute(&db).await.unwrap();
    let clock = Arc::new(AtomicI64::new(START));
    for _ in 0..2 {
        let app = App::open(db.clone(), tick(&clock)).await.unwrap();
        app.snapshot().await.unwrap();
    }
    let kept: i64 = sqlx::query_scalar("select count(*) from area where name = 'kept'").fetch_one(&db).await.unwrap();
    let version: i32 = sqlx::query_scalar("select max(version) from schema_version").fetch_one(&db).await.unwrap();
    assert_eq!((kept, version), (1, 3));
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("drop schema {schema} cascade"))).execute(&db).await.unwrap();
}

#[tokio::test]
async fn batteries_are_forecast_and_the_work_is_joined_into_one_list() {
    let Some(mut b) = Bench::new("batteries").await else { return };
    let run = |cell: &str| -> Vec<f64> {
        let lines = include_str!("../../model/tests/data/li_ion_runs.csv").lines();
        let mut days = vec![f64::NAN; 70];
        lines.filter(|l| l.starts_with(cell)).for_each(|l| {
            let v: Vec<_> = l.split(',').collect();
            days[v[1].parse::<usize>().unwrap()] = v[2].parse().unwrap();
        });
        days
    };
    let li_ion = json!({ "chemistry": "li_ion", "capacity_mah": 2850, "empty_mv": 3365 });
    let flat = json!({ "chemistry": "li_socl2", "capacity_mah": 1000, "empty_mv": 3000 });
    b.post("/device-types", json!({ "id": "hub", "name": "Hub", "hub": true, "interval_s": 86400 })).await;
    b.post("/device-types", json!({ "id": "cell", "name": "Cell", "sensor": true, "interval_s": 86400, "battery": li_ion })).await;
    b.post("/device-types", json!({ "id": "lithium", "name": "Lithium", "sensor": true, "interval_s": 86400 })).await;
    b.post("/device-types/lithium/battery", flat.clone()).await;
    let wrong = json!({ "chemistry": "li_ion", "empty_mv": 0 });
    assert_eq!(b.ask(&b.admin, "POST", "/api/v1/device-types/cell/battery", wrong).await.0, 400);
    assert_eq!(b.ask(&b.admin, "POST", "/api/v1/device-types/none/battery", Value::Null).await.0, 404);

    let north = b.post("/areas", json!({ "parent": b.root, "name": "North", "site": true })).await["id"].as_i64().unwrap();
    let south = b.post("/areas", json!({ "parent": b.root, "name": "South", "site": true })).await["id"].as_i64().unwrap();
    for (id, kind, area) in [("hub-n", "hub", north), ("hub-s", "hub", south), ("empties", "cell", north), ("ending", "cell", north), ("silent-type", "lithium", north)] {
        b.installed(id, kind, area).await;
    }
    for n in 0..6 {
        b.installed(&format!("count-{n}"), "lithium", south).await;
    }
    let (first, second) = (run("b"), run("a"));
    let mut adapter = String::new();
    let begin = b.ms();
    for day in 0..52usize {
        let t = begin + day as i64 * 86_400_000 + 3_600_000;
        b.clock.store(t + 1000, Ordering::SeqCst);
        let mut e = Vec::new();
        let mut tell = |id: &str, hub: &str, status: Value| {
            e.push(json!({ "kind": "heard", "device": id, "hub": hub, "t": t }));
            let mut s = json!({ "kind": "status", "device": id, "t": t });
            s.as_object_mut().unwrap().extend(status.as_object().unwrap().clone());
            e.push(s);
        };
        if first[day] > 0.0 {
            tell("empties", "hub-n", json!({ "battery_mv": first[day] as u32 }));
        }
        if second[day] > 0.0 {
            tell("ending", "hub-n", json!({ "battery_mv": second[day] as u32 }));
        }
        tell("silent-type", "hub-n", json!({ "battery_mv": 3600 }));
        for n in 0..6 {
            // The battery of the last one was changed on day 20: its count began again.
            let used = if n == 5 && day >= 20 { day - 20 } else { day } as f64 * if n == 0 { 4.0 } else { 1.0 };
            tell(&format!("count-{n}"), "hub-s", json!({ "charge_used_mah": used, "battery_mv": 3600 }));
        }
        e.extend(["hub-n", "hub-s"].map(|h| json!({ "kind": "status", "device": h, "t": t })));
        if day % 25 == 0 {
            // Tokens are valid for 30 days.
            adapter = b.token("adapter", b.root).await;
        }
        assert_eq!(b.ask(&adapter, "POST", "/api/v1/events", json!(e)).await.0, 200);
        ingest::check(&b.app).await.unwrap();
    }
    b.admin = b.token("administrator", b.root).await;
    b.app.snapshot().await.unwrap();
    battery::refresh(&b.app).await.unwrap();
    battery::refresh(&b.app).await.unwrap(); // A second time changes nothing.

    // The one that ran out has taught the curve, and its curve tells the end of the other: day 60 in truth, 9 days ahead.
    let types = b.get("/device-types").await;
    let cell = types["device_types"].as_array().unwrap().iter().find(|t| t["id"] == "cell").unwrap().clone();
    assert_eq!(cell["learned"]["batteries"], 1, "{cell}");
    let ending = b.get("/devices/ending/metrics?days=60").await["battery"].clone();
    assert_eq!(ending["from"], "learned_curve");
    let days = ending["empty"]["likely_in_days"].as_i64().unwrap();
    assert!((4..=20).contains(&days), "{ending}");
    assert_eq!(ending["by_day"].as_array().unwrap().len(), second[..52].iter().filter(|v| **v > 0.0).count());

    // Counted charge: 1 mAh a day of 1000 is 42 uA. The changed battery began from full.
    let counted = b.get("/devices/count-5/metrics").await["battery"].clone();
    assert_eq!((counted["from"].clone(), counted["mah_per_day"].clone()), (json!("charge_counter"), json!(1.0)));
    assert_eq!((counted["mean_current_ua"].clone(), counted["percent_left"].clone()), (json!(41.7), json!(97.0)));
    let mute = b.get("/devices/silent-type/metrics").await["battery"].clone();
    assert!(mute["empty"]["likely"].is_null() && mute["not_known_because"].as_str().unwrap().contains("voltage"), "{mute}");

    let f = b.get("/findings").await;
    let of = |kind: &str| f["findings"].as_array().unwrap().iter().filter(|x| x["finding"] == kind).map(|x| x["device"].clone()).collect::<Vec<_>>();
    assert_eq!(of("uses_more_than_others"), [json!("count-0")]);
    assert!(of("battery_ends").contains(&json!("ending")));
    let m = b.get("/metrics").await["batteries"].clone();
    assert_eq!((m["counted"].clone(), m["not_known"].clone()), (json!(9), json!(1)), "{m}");

    // One list: the dead sensor and the ending battery are one trip to North, with two batteries along.
    let next = b.get("/next").await;
    let site = next["sites"][0].clone();
    assert_eq!((site["name"].clone(), site["when"].clone()), (json!("North"), json!("this_week")), "{next}");
    let devices: Vec<_> = site["tasks"].as_array().unwrap().iter().map(|t| t["device"].clone()).collect();
    assert!(devices[..2].contains(&json!("empties")) && devices.contains(&json!("ending")), "{site}");
    let dead = site["tasks"].as_array().unwrap().iter().find(|t| t["device"] == "empties").unwrap();
    assert!(dead["do"].as_str().unwrap().contains("battery") && dead["place_name"] == "place of empties", "{dead}");
    assert_eq!(site["take_along"], json!({ "battery li_ion for cell": 2 }));
    assert!(next["answer"].as_str().unwrap().contains("1 site to visit") && next["answer"].as_str().unwrap().contains("Start with North"));
    // High use is looked into without going there.
    assert_eq!((next["sites"][1]["name"].clone(), next["sites"][1]["when"].clone()), (json!("South"), json!("at_desk")));

    let one = b.get("/next?limit=1").await;
    assert_eq!((one["sites"].as_array().unwrap().len(), one["other_sites"][0]["name"].clone()), (1, json!("South")));

    // A battery that only in the worst case ends in 90 days is left alone. A likely one is changed while there.
    // The battery does not hide a more urgent fault of the same device.
    let mute = |n: &Value| n["sites"][0]["tasks"].as_array().unwrap().iter().find(|t| t["device"] == "silent-type").cloned();
    let today = b.app.now().date_naive();
    for (likely, when) in [(200, None), (80, Some("while_there"))] {
        sqlx::query("update battery set empty_earliest = $1, empty_likely = $2 where device_id = 'silent-type'")
            .bind(today + Duration::days(70)).bind(today + Duration::days(likely)).execute(&b.app.db).await.unwrap();
        let task = mute(&b.get("/next").await);
        assert_eq!(task.as_ref().map(|t| t["when"].as_str().unwrap()), when, "{task:?}");
    }
    for back in 1..5i32 {
        sqlx::query("insert into sensor_day values ($1, $2, 50, 50, 0, 1, 1) on conflict (device_id, day) do update set heard = 50, lost = 50")
            .bind("silent-type").bind(today - Duration::days(back.into())).execute(&b.app.db).await.unwrap();
    }
    let task = mute(&b.get("/next").await).unwrap();
    assert!(task["when"] == "next_trip" && !task["do"].as_str().unwrap().contains("battery."), "{task}");
    assert_eq!(task["reasons"].as_array().unwrap().len(), 2, "{task}");

    // A viewer of the other site is told of that site only.
    let viewer = b.token("viewer", south).await;
    let theirs = b.ask(&viewer, "GET", "/api/v1/next", Value::Null).await.1;
    assert!(!theirs.to_string().contains("North") && !theirs.to_string().contains("ending"), "{theirs}");
    assert!(theirs["answer"].as_str().unwrap().starts_with("Nothing needs a visit"), "{theirs}");
    assert_eq!(b.ask(&viewer, "POST", "/api/v1/device-types/cell/battery", Value::Null).await.0, 403);

    // Both hubs silent: their common cause comes first.
    b.pass(Duration::days(6));
    ingest::check(&b.app).await.unwrap();
    let next = b.get("/next").await;
    assert!(next["every_hub_silent"] == true && next["answer"].as_str().unwrap().starts_with("Every hub is silent"), "{next}");
    assert_eq!(next["sites_by_when"]["now"], 2);
    b.end().await;
}

#[tokio::test]
async fn page_is_open_to_all_but_holds_nothing_and_runs_only_its_own_code() {
    let Some(b) = Bench::new("page").await else { return };
    for (path, kind) in [("/", "text/html"), ("/page.css", "text/css"), ("/page.js", "text/javascript")] {
        let answer = b.web.clone().oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(answer.status(), 200, "{path}");
        let header = |name: &str| answer.headers()[name].to_str().unwrap().to_string();
        assert!(header("content-type").starts_with(kind), "{path}");
        let policy = header("content-security-policy");
        assert!(policy.contains("default-src 'none'") && policy.contains("frame-ancestors 'none'") && !policy.contains("unsafe"), "{policy}");
        assert_eq!(header("referrer-policy"), "no-referrer");
    }
    // Every element that the script looks for is on the page.
    let (html, js) = (include_str!("../src/page/index.html"), include_str!("../src/page/page.js"));
    for id in js.split("$('").skip(1).filter_map(|s| s.split('\'').next()) {
        assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
    }
    assert!(!js.contains("innerHTML"));
    b.end().await;
}
