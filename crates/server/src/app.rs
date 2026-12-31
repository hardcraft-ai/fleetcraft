// SPDX-License-Identifier: Apache-2.0
use crate::error::*;
use chrono::{DateTime, Utc};
use fleetcraft_model::{Event, Factors, Fleet, Millis};
use serde_json::Value;
use sqlx::{postgres::PgPool, types::Json, PgConnection};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::Mutex;

/// What has been changed in the tables since version 1, in order.
const CHANGES: [&str; 2] = [include_str!("schema2.sql"), include_str!("schema3.sql")];

/// The clock can be replaced, so that a day of a simulated fleet passes in a moment.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The model and how far in the events it is. Both change together, under one lock.
pub struct Live {
    pub fleet: Fleet,
    pub seq: i64,
}

#[derive(Clone)]
pub struct App {
    pub db: PgPool,
    pub live: Arc<Mutex<Live>>,
    clock: Clock,
}

/// One line of the audit log.
pub struct Change<'a> {
    pub who: &'a str,
    pub action: &'a str,
    pub object: String,
    pub area: i64,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

pub fn millis(t: DateTime<Utc>) -> Millis {
    t.timestamp_millis().max(0) as Millis
}

pub fn time(t: Millis) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(i64::try_from(t).ok()?)
}

impl App {
    /// Makes the tables if there are none, and brings the model up to date with the events.
    pub async fn open(db: PgPool, clock: Clock) -> Result<Self> {
        let mut tx = db.begin().await?;
        sqlx::query("select pg_advisory_xact_lock(7078110001)").execute(&mut *tx).await?;
        let made: bool = sqlx::query_scalar("select to_regclass('area') is not null").fetch_one(&mut *tx).await?;
        if !made {
            sqlx::raw_sql(include_str!("schema.sql")).execute(&mut *tx).await?;
        }
        sqlx::raw_sql("create table if not exists schema_version (version integer primary key)").execute(&mut *tx).await?;
        let version: Option<i32> = sqlx::query_scalar("select max(version) from schema_version").fetch_one(&mut *tx).await?;
        for (n, change) in (2..).zip(CHANGES).skip_while(|(n, _)| *n <= version.unwrap_or(1)) {
            sqlx::raw_sql(change).execute(&mut *tx).await?;
            sqlx::query("insert into schema_version values ($1)").bind(n).execute(&mut *tx).await?;
        }
        tx.commit().await?;

        let stored: Option<(i64, Json<Fleet>)> = sqlx::query_as("select seq, fleet from snapshot").fetch_optional(&db).await?;
        let (seq, fleet) = stored.map_or_else(|| (0, Fleet::new(Factors::default())), |(s, f)| (s, f.0));
        let app = Self { db, live: Arc::new(Mutex::new(Live { fleet, seq })), clock };
        app.sync().await?;
        let mut live = app.live.lock().await;
        loop {
            let rows: Vec<(i64, DateTime<Utc>, Json<Event>)> =
                sqlx::query_as("select seq, arrived, body from event where seq > $1 order by seq limit 10000")
                    .bind(live.seq)
                    .fetch_all(&app.db)
                    .await?;
            let Some(last) = rows.last().map(|r| r.0) else { break };
            for (_, arrived, event) in &rows {
                // A device may have been taken out of use since: then its events say nothing any more.
                let _ = live.fleet.apply(event, millis(*arrived));
            }
            live.seq = last;
        }
        live.fleet.start(millis(app.now()));
        drop(live);
        Ok(app)
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Tells the model which devices are in the field, with what interval and on which site.
    pub async fn sync(&self) -> Result<()> {
        let mut live = self.live.lock().await;
        let areas: Vec<(i64, Option<i64>, bool)> =
            sqlx::query_as("select id, parent_id, site from area").fetch_all(&self.db).await?;
        let areas: BTreeMap<i64, (Option<i64>, bool)> = areas.into_iter().map(|(id, up, site)| (id, (up, site))).collect();
        // The nearest site above, or the root when there is none.
        let site = |mut area: i64| loop {
            match areas.get(&area) {
                Some((Some(up), false)) => area = *up,
                _ => return area.to_string(),
            }
        };
        let devices: Vec<(String, i64, bool, bool, i32)> = sqlx::query_as(
            "select d.id, d.area_id, t.hub, t.sensor, coalesce(d.interval_s, t.interval_s)
             from device d join device_type t on t.id = d.type_id where d.life in ('installed', 'in_use')",
        )
        .fetch_all(&self.db)
        .await?;
        let mut kinds = BTreeMap::new();
        for (id, area, hub, sensor, interval) in devices {
            let interval = interval as Millis * 1000;
            if hub {
                live.fleet.add_hub(&id, &site(area), interval);
            }
            if sensor {
                live.fleet.add_sensor(&id, &site(area), interval);
            }
            kinds.insert(id, (hub, sensor));
        }
        live.fleet.retain(|id| kinds.get(id).is_some_and(|k| k.0), |id| kinds.get(id).is_some_and(|k| k.1));
        Ok(())
    }

    /// Stores the model's memory and what it has counted. Both or neither, so that after a crash nothing counts twice.
    pub async fn snapshot(&self) -> Result<()> {
        let mut live = self.live.lock().await;
        let mut tx = self.db.begin().await?;
        crate::metrics::store(&mut tx, live.fleet.counts()).await?;
        sqlx::query(
            "insert into snapshot (seq, fleet, at) values ($1, $2, $3)
             on conflict (one) do update set seq = excluded.seq, fleet = excluded.fleet, at = excluded.at",
        )
        .bind(live.seq)
        .bind(Json(&live.fleet))
        .bind(self.now())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        live.fleet.clear_counts();
        Ok(())
    }

    /// Writes to the audit log, in the same transaction as the change itself.
    pub async fn audit(&self, tx: &mut PgConnection, c: Change<'_>) -> Result<()> {
        sqlx::query("insert into audit (t, who, action, object, area_id, before, after) values ($1, $2, $3, $4, $5, $6, $7)")
            .bind(self.now())
            .bind(c.who)
            .bind(c.action)
            .bind(c.object)
            .bind(c.area)
            .bind(c.before)
            .bind(c.after)
            .execute(tx)
            .await?;
        Ok(())
    }
}
