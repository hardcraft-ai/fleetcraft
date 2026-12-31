// SPDX-License-Identifier: Apache-2.0
//! Questions about the fleet. REST and MCP both answer from here, so they can never disagree.
use crate::{app::*, auth::*, error::*};
use chrono::{DateTime, Utc};
use fleetcraft_model::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{postgres::PgArguments, query::QueryScalar, types::Json, Postgres};
use std::collections::{BTreeMap, BTreeSet};

/// Rows that the database has already made into JSON.
async fn rows(app: &App, q: QueryScalar<'_, Postgres, Json<Value>, PgArguments>) -> Result<Vec<Value>> {
    Ok(q.fetch_all(&app.db).await?.into_iter().map(|j| j.0).collect())
}

fn page(limit: Option<i64>, most: i64) -> i64 {
    limit.unwrap_or(100).clamp(1, most)
}

fn name(state: Connection) -> String {
    json!(state).as_str().unwrap_or_default().to_string()
}

pub async fn overview(app: &App, c: &Caller) -> Result<Value> {
    c.need(Role::Viewer)?;
    let devices: Vec<(String, bool, String)> = sqlx::query_as(
        "select d.id, t.hub, d.life from device d join device_type t on t.id = d.type_id
         where d.area_id in (select below($1))",
    )
    .bind(c.area)
    .fetch_all(&app.db)
    .await?;
    let alarms: (i64, i64) = sqlx::query_as(
        "select count(*), count(*) filter (where acknowledged is null) from alarm
         where ended is null and area_id in (select below($1))",
    )
    .bind(c.area)
    .fetch_one(&app.db)
    .await?;
    let now = app.now();
    let live = app.live.lock().await;
    let mut hubs: BTreeMap<String, u32> = BTreeMap::new();
    let mut sensors = hubs.clone();
    let mut elsewhere = hubs.clone();
    for (id, hub, life) in devices {
        let (group, key) = match live.fleet.connection(&id, millis(now)) {
            Some(state) if hub => (&mut hubs, name(state)),
            Some(state) => (&mut sensors, name(state)),
            None => (&mut elsewhere, life),
        };
        *group.entry(key).or_insert(0) += 1;
    }
    Ok(json!({
        "at": now,
        "hubs": hubs,
        "sensors": sensors,
        "not_in_the_field": elsewhere,
        "alarms": { "active": alarms.0, "not_acknowledged": alarms.1 },
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSearch {
    /// Part of the device's id, its type, or the name of its place or area.
    pub q: Option<String>,
    pub connection: Option<Connection>,
    pub life: Option<String>,
    pub area: Option<i64>,
    /// Continue after this id.
    pub after: Option<String>,
    pub limit: Option<i64>,
}

pub async fn devices(app: &App, c: &Caller, s: DeviceSearch) -> Result<Value> {
    c.need(Role::Viewer)?;
    let now = millis(app.now());
    let ids: Option<Vec<String>> = match s.connection {
        Some(wanted) => Some(app.live.lock().await.fleet.in_state(wanted, now).map(String::from).collect()),
        None => None,
    };
    let limit = page(s.limit, 1000);
    let q = sqlx::query_scalar(
        "select jsonb_build_object('id', d.id, 'type', d.type_id, 'hub', t.hub, 'life', d.life, 'area', d.area_id,
                'area_name', a.name, 'place', p.id, 'place_name', p.name)
         from device d join device_type t on t.id = d.type_id join area a on a.id = d.area_id
         left join placement l on l.device_id = d.id and l.until is null left join place p on p.id = l.place_id
         where d.area_id in (select below($1))
           and ($2::text is null or strpos(lower(concat_ws(' ', d.id, d.type_id, p.name, a.name)), lower($2)) > 0)
           and ($3::text[] is null or d.id = any($3))
           and ($4::bigint is null or d.area_id in (select below($4)))
           and ($5::text is null or d.id > $5)
           and ($6::text is null or d.life = $6)
         order by d.id limit $7",
    );
    let q = q.bind(c.area).bind(s.q).bind(ids).bind(s.area).bind(s.after).bind(s.life).bind(limit + 1);
    let mut found = rows(app, q).await?;
    let more = found.len() as i64 > limit;
    found.truncate(limit as usize);
    let live = app.live.lock().await;
    for d in &mut found {
        let id = d["id"].as_str().unwrap_or_default().to_string();
        d["connection"] = json!(live.fleet.connection(&id, now));
        d["last_heard"] = json!(live.fleet.last_heard(&id).and_then(time));
    }
    let next = found.last().filter(|_| more).map(|d| d["id"].clone());
    Ok(json!({ "devices": found, "next_after": next }))
}

pub async fn device(app: &App, c: &Caller, id: &str) -> Result<Value> {
    c.need(Role::Viewer)?;
    let q = sqlx::query_scalar(
        "select jsonb_build_object('id', d.id, 'type', d.type_id, 'hub', t.hub, 'sensor', t.sensor, 'life', d.life,
            'interval_s', coalesce(d.interval_s, t.interval_s), 'area', d.area_id, 'area_name', a.name,
            'placements', coalesce((select jsonb_agg(jsonb_build_object('place', p.id, 'place_name', p.name,
                                                                        'since', l.since, 'until', l.until) order by l.since desc)
                                    from placement l join place p on p.id = l.place_id
                                    where l.device_id = d.id and p.area_id in (select below($2))), '[]'),
            'status', (select e.body - 'kind' - 'device' || jsonb_build_object('t', e.t) from event e
                       where e.device_id = d.id and e.kind = 'status' order by e.t desc limit 1),
            'measurements', coalesce((select jsonb_agg(m) from (
                select distinct on (e.about) e.about quantity, e.t, e.body->'value' as value, e.body->'unit' as unit
                from event e where e.device_id = d.id and e.kind = 'measurement' order by e.about, e.t desc) m), '[]'))
         from device d join device_type t on t.id = d.type_id join area a on a.id = d.area_id
         where d.id = $1 and d.area_id in (select below($2))",
    );
    let mut d = rows(app, q.bind(id).bind(c.area)).await?.pop().ok_or_else(|| Error::not_found("device"))?;
    // Devices outside the caller's area are not named.
    let mine: Vec<String> = sqlx::query_scalar("select id from device where area_id in (select below($1))")
        .bind(c.area)
        .fetch_all(&app.db)
        .await?;
    let mine: BTreeSet<&str> = mine.iter().map(String::as_str).collect();
    let live = app.live.lock().await;
    let fleet = &live.fleet;
    d["connection"] = json!(fleet.connection(id, millis(app.now())));
    d["last_heard"] = json!(fleet.last_heard(id).and_then(time));
    if d["sensor"] == true {
        let hubs = fleet.receptions(id).filter(|(hub, _)| mine.contains(hub));
        let share = |s: f32| (f64::from(s) * 100.0).round() / 100.0;
        let hubs = hubs.map(|(hub, r)| json!({ "hub": hub, "share": share(r.share), "rssi": r.rssi, "last": time(r.last) }));
        d["heard_by"] = hubs.collect();
        d["main_hub"] = json!(fleet.main_hub(id).filter(|h| mine.contains(h)));
    }
    if d["hub"] == true {
        d["silent_without_it"] = fleet.depend_on(id).into_iter().filter(|s| mine.contains(s)).map(Value::from).collect();
    }
    Ok(d)
}

pub async fn areas(app: &App, c: &Caller) -> Result<Value> {
    c.need(Role::Viewer)?;
    let q = sqlx::query_scalar(
        "select jsonb_build_object('id', id, 'parent', case when id = $1 then null else parent_id end, 'name', name, 'site', site)
         from area where id in (select below($1)) order by id",
    );
    Ok(json!({ "areas": rows(app, q.bind(c.area)).await? }))
}

pub async fn places(app: &App, c: &Caller, area: Option<i64>) -> Result<Value> {
    c.need(Role::Viewer)?;
    let q = sqlx::query_scalar(
        "select jsonb_build_object('id', p.id, 'area', p.area_id, 'name', p.name, 'lat', p.lat, 'lon', p.lon,
                'accuracy_m', p.accuracy_m, 'directions', p.directions, 'device', l.device_id)
         from place p left join placement l on l.place_id = p.id and l.until is null
         where p.area_id in (select below($1)) and ($2::bigint is null or p.area_id in (select below($2))) order by p.id",
    );
    Ok(json!({ "places": rows(app, q.bind(c.area).bind(area)).await? }))
}

pub async fn types(app: &App, c: &Caller) -> Result<Value> {
    c.need(Role::Viewer)?;
    Ok(json!({ "device_types": rows(app, sqlx::query_scalar("select to_jsonb(t) from device_type t order by id")).await? }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub quantity: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
}

/// The curve of a place, whichever devices have been there. The newest come first.
pub async fn measurements(app: &App, c: &Caller, place: i64, r: Range) -> Result<Value> {
    c.need(Role::Viewer)?;
    let area: Option<i64> = sqlx::query_scalar("select area_id from place where id = $1").bind(place).fetch_optional(&app.db).await?;
    c.reach(&app.db, area.ok_or_else(|| Error::not_found("place"))?, "place").await?;
    let q = sqlx::query_scalar(
        "select jsonb_build_object('t', e.t, 'quantity', e.about, 'value', e.body->'value', 'unit', e.body->'unit', 'device', e.device_id)
         from placement l join event e on e.device_id = l.device_id and e.kind = 'measurement'
              and e.t >= l.since and (l.until is null or e.t < l.until)
         where l.place_id = $1 and ($2::text is null or e.about = $2)
           and ($3::timestamptz is null or e.t >= $3) and ($4::timestamptz is null or e.t < $4)
         order by e.t desc, e.about limit $5",
    );
    let q = q.bind(place).bind(r.quantity).bind(r.from).bind(r.to).bind(page(r.limit, 10_000));
    Ok(json!({ "measurements": rows(app, q).await? }))
}

pub async fn alarms(app: &App, c: &Caller, ended: bool, limit: Option<i64>) -> Result<Value> {
    c.need(Role::Viewer)?;
    let q = sqlx::query_scalar(
        "select jsonb_build_object('id', m.id, 'kind', m.kind, 'object', m.object, 'area', m.area_id, 'area_name', a.name,
                'silenced_sensors', m.silenced, 'raised', m.raised, 'acknowledged', m.acknowledged,
                'acknowledged_by', m.acknowledged_by, 'ended', m.ended)
         from alarm m join area a on a.id = m.area_id
         where m.area_id in (select below($1)) and ($2 or m.ended is null) order by m.id desc limit $3",
    );
    Ok(json!({ "alarms": rows(app, q.bind(c.area).bind(ended).bind(page(limit, 1000))).await? }))
}

pub async fn audit(app: &App, c: &Caller, before: Option<i64>, limit: Option<i64>) -> Result<Value> {
    c.need(Role::Maintainer)?;
    let q = sqlx::query_scalar(
        "select to_jsonb(u) from audit u
         where area_id in (select below($1)) and ($2::bigint is null or seq < $2) order by seq desc limit $3",
    );
    Ok(json!({ "audit": rows(app, q.bind(c.area).bind(before).bind(page(limit, 1000))).await? }))
}

pub async fn tokens(app: &App, c: &Caller) -> Result<Value> {
    c.need(Role::Administrator)?;
    let q = sqlx::query_scalar("select to_jsonb(t) - 'hash' from token t where area_id in (select below($1)) order by id");
    Ok(json!({ "tokens": rows(app, q.bind(c.area)).await? }))
}
