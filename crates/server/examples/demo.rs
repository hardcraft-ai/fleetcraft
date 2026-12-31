// SPDX-License-Identifier: Apache-2.0
//! A small made-up fleet with something to do, to look at the page. `DATABASE_URL=... cargo run --example demo`
//! It lives in a schema of its own, which is dropped at Ctrl-C.
use chrono::{DateTime, Duration, Utc};
use fleetcraft_server::{app::App, auth::*, battery, change, connect, ingest, rest};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};

const DAYS: i64 = 30;
const HOUR: i64 = 3_600_000;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let schema = format!("fleetcraft_demo_{}", std::process::id());
    let db = connect(&std::env::var("DATABASE_URL")?, &schema).await?;
    let done = tokio::select! {
        r = run(db.clone()) => r,
        _ = tokio::signal::ctrl_c() => Ok(()),
    };
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("drop schema {schema} cascade"))).execute(&db).await?;
    done
}

/// The names, and the days ago when each went silent.
struct Site {
    name: &'static str,
    at: (f64, f64),
    places: [&'static str; 5],
    hubs_silent: [Option<i64>; 2],
}

const SITES: [Site; 4] = [
    Site { name: "North field", at: (50.02, 3.01), places: ["Gate", "Well", "Barley east", "Barley west", "Pump house"], hubs_silent: [None, None] },
    Site { name: "Orchard", at: (50.05, 3.08), places: ["Row 1", "Row 7", "Row 12", "Cold store", "Packing hall"], hubs_silent: [None, Some(1)] },
    Site { name: "Greenhouses", at: (49.97, 3.04), places: ["House A", "House B", "House C", "Boiler", "Seedlings"], hubs_silent: [None, None] },
    Site { name: "River meadow", at: (49.99, 2.93), places: ["Bridge", "Bend", "Old oak", "Ditch", "Weir"], hubs_silent: [Some(2), Some(2)] },
];

async fn run(db: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let end = Utc::now();
    let behind = Arc::new(AtomicI64::new(DAYS * 24 * HOUR));
    let clock = {
        let behind = behind.clone();
        Arc::new(move || Utc::now() - Duration::milliseconds(behind.load(Ordering::SeqCst)))
    };
    let app = App::open(db, clock).await?;
    let root = sqlx::query_scalar("select id from area where parent_id is null").fetch_one(&app.db).await?;
    let me = Caller { name: "demo".into(), role: Role::Administrator, area: root };
    let adapter = Caller { name: "demo adapter".into(), role: Role::Adapter, area: root };

    let li_ion = json!({ "chemistry": "li_ion", "capacity_mah": 2850, "empty_mv": 3365 });
    change::device_type(&app, &me, serde_json::from_value(json!({ "id": "hub", "name": "Hub", "hub": true, "interval_s": 3600 }))?).await?;
    let soil = json!({ "id": "soil-probe", "name": "Soil probe", "sensor": true, "interval_s": 3600, "battery": li_ion });
    change::device_type(&app, &me, serde_json::from_value(soil)?).await?;

    let mut hubs: Vec<(String, Option<i64>)> = Vec::new();
    let mut sensors: Vec<(String, usize)> = Vec::new();
    for (n, s) in SITES.iter().enumerate() {
        let area = change::area(&app, &me, change::NewArea { parent: root, name: s.name.into(), site: true }).await?["id"].as_i64().unwrap_or(root);
        let names = ["Mast", "Shed roof"].iter().map(|p| ("hub", *p)).chain(s.places.iter().map(|p| ("soil-probe", *p)));
        for (i, (kind, place)) in names.enumerate() {
            let id = format!("{}-{}{}", if kind == "hub" { "hub" } else { "probe" }, n + 1, i + 1);
            change::device(&app, &me, serde_json::from_value(json!({ "id": id, "type": kind }))?).await?;
            let new = change::NewPlace {
                area,
                name: place.into(),
                lat: Some(s.at.0 + i as f64 * 0.001),
                lon: Some(s.at.1 + i as f64 * 0.0013),
                accuracy_m: None,
                directions: (i % 3 == 0).then(|| "From the yard past the gate, on the left side of the path.".into()),
            };
            let place = change::place(&app, &me, new).await?["id"].as_i64().unwrap_or_default();
            change::install(&app, &me, place, change::Install { device: id.clone(), old_goes_to: None }).await?;
            if kind == "hub" {
                hubs.push((id, s.hubs_silent[i]));
            } else {
                sensors.push((id, n));
            }
        }
    }

    for hour in 0..DAYS * 24 {
        let t = (end - Duration::hours(DAYS * 24 - hour)).timestamp_millis() + 60_000;
        let on = |silent: &Option<i64>| silent.is_none_or(|d| hour < (DAYS - d) * 24);
        let mut events: Vec<Value> = Vec::new();
        for (id, _) in hubs.iter().filter(|h| on(&h.1)) {
            events.push(json!({ "kind": "status", "device": id, "t": t }));
        }
        for (n, (id, site)) in sensors.iter().enumerate() {
            let day = hour as f64 / 24.0;
            // The second probe stops with a full battery, the fourth is badly heard, the first and the eighth soon run out.
            if (n == 1 && hour > (DAYS - 3) * 24) || (n == 3 && hour % 5 == 0) {
                continue;
            }
            let fall = match n {
                0 => 21.0,
                7 => 17.0,
                12 => 12.5,
                _ => 3.0 + n as f64 * 0.1,
            };
            let mut heard = false;
            for (hub, _) in hubs[site * 2..site * 2 + 2].iter().filter(|h| on(&h.1)) {
                events.push(json!({ "kind": "heard", "device": id, "hub": hub, "t": t, "rssi": -80 }));
                heard = true;
            }
            if heard && hour % 6 == 0 {
                events.push(json!({ "kind": "status", "device": id, "t": t, "battery_mv": (4100.0 - fall * day) as u32 }));
            }
        }
        behind.store(end.timestamp_millis() - t - 1000, Ordering::SeqCst);
        ingest::events(&app, &adapter, serde_json::from_value(json!(events))?).await?;
        ingest::check(&app).await?;
    }
    behind.store(0, Ordering::SeqCst);
    ingest::check(&app).await?;
    app.snapshot().await?;
    battery::refresh(&app).await?;

    let token = change::token(&app, &me, change::NewToken { name: "demo".into(), role: Role::Operator, area: None, days: Some(1) }).await?;
    let listener = tokio::net::TcpListener::bind(std::env::var("FLEETCRAFT_LISTEN").unwrap_or("127.0.0.1:8091".into())).await?;
    let now: DateTime<Utc> = app.now();
    println!("A made-up fleet as of {now:.0?}\nhttp://{}/#{}", listener.local_addr()?, token["token"].as_str().unwrap_or_default());
    axum::serve(listener, rest::router(app)).await?;
    Ok(())
}
