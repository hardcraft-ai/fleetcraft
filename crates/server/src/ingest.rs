// SPDX-License-Identifier: Apache-2.0
//! Events in, alarms out.
use crate::{app::*, auth::*, error::*};
use chrono::{DateTime, Duration, Utc};
use fleetcraft_model::{Alarm, Event};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MOST_EVENTS: usize = 10_000;

/// Kind, device, hub, what it is about, and time: together the key of an event.
fn key(e: &Event) -> (&'static str, &str, &str, &str, u64) {
    match e {
        Event::Heard { device, hub, t, .. } => ("heard", device, hub, "", *t),
        Event::Measurement { device, t, quantity, .. } => ("measurement", device, "", quantity, *t),
        Event::Status { device, t, .. } => ("status", device, "", "", *t),
        Event::Reply { device, t, command, .. } => ("reply", device, "", command, *t),
    }
}

/// Stores a batch and tells the model. What cannot be used is named in the answer and does not stop the rest.
pub async fn events(app: &App, caller: &Caller, events: Vec<Event>) -> Result<Value> {
    if caller.role != Role::Adapter {
        return Err(Error::forbidden("events are brought in with a token of the role adapter"));
    }
    if events.len() > MOST_EVENTS {
        return Err(Error::bad(format!("at most {MOST_EVENTS} events at a time")));
    }
    let mut live = app.live.lock().await;
    let now = app.now();
    let named: BTreeSet<String> = events.iter().flat_map(|e| [key(e).1.to_string(), key(e).2.to_string()]).collect();
    let known: Vec<String> = sqlx::query_scalar(
        "select id from device where life in ('installed', 'in_use') and area_id in (select below($1)) and id = any($2)",
    )
    .bind(caller.area)
    .bind(named.into_iter().collect::<Vec<_>>())
    .fetch_all(&app.db)
    .await?;
    let known: BTreeSet<String> = known.into_iter().collect();

    let (mut good, mut strangers, mut wrong_time) = (Vec::new(), BTreeSet::new(), 0);
    for e in events {
        let (_, device, hub, _, t) = key(&e);
        let stranger = [device, hub].into_iter().find(|id| !id.is_empty() && !known.contains(*id));
        if let Some(who) = stranger {
            strangers.insert(who.to_string());
        } else if let Some(t) = time(t).filter(|t| *t <= now + Duration::minutes(5)) {
            good.push((t, e));
        } else {
            // From the future: the device would look alive until then.
            wrong_time += 1;
        }
    }

    let column = |f: fn(&Event) -> &str| good.iter().map(|(_, e)| f(e).to_string()).collect::<Vec<_>>();
    let new = sqlx::query(
        "insert into event (arrived, t, kind, device_id, hub_id, about, body)
         select $1, * from unnest($2::timestamptz[], $3::text[], $4::text[], $5::text[], $6::text[], $7::jsonb[])
         on conflict do nothing",
    )
    .bind(now)
    .bind(good.iter().map(|(t, _)| *t).collect::<Vec<DateTime<Utc>>>())
    .bind(column(|e| key(e).0))
    .bind(column(|e| key(e).1))
    .bind(column(|e| key(e).2))
    .bind(column(|e| key(e).3))
    .bind(good.iter().map(|(_, e)| json!(e)).collect::<Vec<Value>>())
    .execute(&app.db)
    .await?
    .rows_affected();
    live.seq = sqlx::query_scalar("select coalesce(max(seq), 0) from event").fetch_one(&app.db).await?;
    for (_, e) in &good {
        if let Err(unusable) = live.fleet.apply(e, millis(now)) {
            strangers.insert(unusable.0); // Said to be a hub but is not of such a type, or the other way round.
        }
    }
    Ok(json!({ "stored": new, "repeated": good.len() as u64 - new, "wrong_time": wrong_time, "unknown_devices": strangers }))
}

/// Compares the alarms of the model with the stored ones: raises the new, ends those whose cause has gone.
/// Also takes into use the installed devices that have been heard.
pub async fn check(app: &App) -> Result<()> {
    let now = app.now();
    let ms = millis(now);
    let installed: Vec<String> = sqlx::query_scalar("select id from device where life = 'installed'").fetch_all(&app.db).await?;
    let (alarms, heard) = {
        let live = app.live.lock().await;
        let mut alarms: BTreeMap<(String, String), i32> = BTreeMap::new();
        for a in live.fleet.alarms(ms) {
            let (kind, object, silenced) = match a {
                Alarm::SiteOffline { site } => ("site_offline", site.clone(), live.fleet.unknown_at(&site, ms)),
                Alarm::HubOffline { hub } => ("hub_offline", hub.clone(), live.fleet.depend_on(&hub).len()),
                Alarm::SensorOffline { sensor } => ("sensor_offline", sensor, 0),
            };
            alarms.insert((kind.into(), object), silenced as i32);
        }
        let heard: Vec<String> = installed.into_iter().filter(|d| live.fleet.last_heard(d).is_some()).collect();
        (alarms, heard)
    };

    let mut tx = app.db.begin().await?;
    for id in heard {
        let area: Option<i64> =
            sqlx::query_scalar("update device set life = 'in_use' where id = $1 and life = 'installed' returning area_id")
                .bind(&id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(area) = area {
            let change = Change {
                who: "fleetcraft",
                action: "first heard",
                object: format!("device {id}"),
                area,
                before: Some(json!({ "life": "installed" })),
                after: Some(json!({ "life": "in_use" })),
            };
            app.audit(&mut tx, change).await?;
        }
    }
    let active: Vec<(i64, String, String)> =
        sqlx::query_as("select id, kind, object from alarm where ended is null").fetch_all(&mut *tx).await?;
    let ended: Vec<i64> =
        active.iter().filter(|(_, k, o)| !alarms.contains_key(&(k.clone(), o.clone()))).map(|(id, ..)| *id).collect();
    sqlx::query("update alarm set ended = $2 where id = any($1)").bind(ended).bind(now).execute(&mut *tx).await?;
    let active: BTreeSet<(String, String)> = active.into_iter().map(|(_, k, o)| (k, o)).collect();
    for ((kind, object), silenced) in alarms.into_iter().filter(|(k, _)| !active.contains(k)) {
        // The object may have been removed since the model was asked: then no row is made.
        sqlx::query(
            "insert into alarm (kind, object, area_id, silenced, raised)
             select $1, $2, area, $3, $4 from (
               select id area from area where $1 = 'site_offline' and id::text = $2
               union all select area_id from device where $1 <> 'site_offline' and id = $2) x
             on conflict do nothing",
        )
        .bind(kind)
        .bind(object)
        .bind(silenced)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
