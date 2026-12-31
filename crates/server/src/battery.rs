// SPDX-License-Identifier: Apache-2.0
//! The batteries of the fleet: learns how each type runs out, and tells when the present ones will.
use crate::{
    app::App,
    error::*,
    metrics::{at, round, sorted},
};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use fleetcraft_model::battery::{self as model, Battery, Curve};
use serde_json::{json, Value};
use sqlx::types::Json;
use std::collections::BTreeMap;

pub const COUNTER: &str = "charge_counter";
/// A curve is learned from this many of the newest batteries that ran out.
const TEACHERS: i64 = 20;
/// Fewer batteries than this do not show what is usual.
const COMPANY: usize = 5;
/// Days that are kept apart. Older ones are read as weeks.
const NEAR: i64 = 60;

type Days = Vec<(u32, f64)>;

fn number(d: NaiveDate) -> u32 {
    (d - DateTime::<Utc>::UNIX_EPOCH.date_naive()).num_days().max(0) as u32
}

struct State {
    since: u32,
    last: u32,
    basis: Option<&'static str>,
    unknown: Option<&'static str>,
    forecast: Option<model::Forecast>,
}

/// The present battery by the device's own count, if it counts.
fn counted(used: &Days, capacity: Option<f64>) -> Option<Days> {
    let start = (1..used.len()).rev().find(|i| used[*i].1 < used[i - 1].1).unwrap_or(0);
    let c = capacity.filter(|_| !used.is_empty())?;
    Some(used[start..].iter().map(|d| (d.0, (100.0 * (1.0 - d.1 / c)).max(0.0))).collect())
}

fn state(battery: &Battery, curve: Option<&(Curve, &'static str)>, volts: &Days, used: &Days) -> Option<State> {
    let (last, first) = (volts.last().or(used.last())?.0, volts.first().or(used.first())?.0);
    let (days, basis) = match (counted(used, battery.capacity_mah), curve) {
        (Some(days), _) => (days, COUNTER),
        (None, _) if battery.chemistry.flat() => {
            let why = "the voltage of this kind says little: the device should count its charge, and capacity_mah be given";
            return Some(State { since: first, last, basis: None, unknown: Some(why), forecast: None });
        }
        (None, None) => {
            let why = "no curve yet: give one, or wait until one of this type has run out";
            return Some(State { since: first, last, basis: None, unknown: Some(why), forecast: None });
        }
        (None, Some((curve, basis))) => (volts.iter().map(|d| (d.0, model::left(curve, d.1))).collect(), *basis),
    };
    let forecast = model::forecast(&days);
    let unknown = match forecast {
        None => Some("too few days with this battery"),
        Some(f) if f.per_day.is_none() => Some("has hardly fallen yet: only the earliest end can be told"),
        _ => None,
    };
    Some(State { since: days.first().map_or(first, |d| d.0), last: days.last().map_or(last, |d| d.0), basis: Some(basis), unknown, forecast })
}

/// Learns from the batteries that have run out, and computes the state of the present ones again.
pub async fn refresh(app: &App) -> Result<()> {
    let types: Vec<(String, Json<Battery>)> =
        sqlx::query_as("select id, battery from device_type where battery is not null").fetch_all(&app.db).await?;
    let now = app.now();
    for (kind, battery) in types {
        let general = battery.general();
        let mut volts: BTreeMap<String, Days> = BTreeMap::new();
        let mut used: BTreeMap<String, Days> = BTreeMap::new();
        let rows: Vec<(String, NaiveDate, Option<f64>, Option<f64>)> = sqlx::query_as(
            "select b.device_id, case when b.day >= $2 then b.day else greatest(date_trunc('week', b.day)::date, s.since) end d,
                    sum(b.mv_sum) / nullif(sum(b.mv_count), 0), max(b.used_mah)
             from battery_day b join device x on x.id = b.device_id left join battery s on s.device_id = b.device_id
             where x.type_id = $1 and x.life in ('installed', 'in_use') and (s.since is null or b.day >= s.since)
             group by 1, 2 order by 1, 2",
        )
        .bind(&kind)
        .bind(now.date_naive() - Duration::days(NEAR))
        .fetch_all(&app.db)
        .await?;
        for (id, day, mv, mah) in rows {
            if let Some(mv) = mv {
                volts.entry(id.clone()).or_default().push((number(day), mv));
            }
            if let Some(mah) = mah {
                used.entry(id).or_default().push((number(day), mah));
            }
        }

        for (id, days) in &mut volts {
            let mut all = model::batteries(days);
            for run in all.iter().filter_map(|b| model::whole_run(b, battery.empty_mv)) {
                let (since, ended) = (crate::metrics::date(run[0].0), crate::metrics::date(run[run.len() - 1].0));
                sqlx::query(
                    "insert into battery_run (type_id, device_id, since, ended, days) select $1, $2, $3, $4, $5
                     where not exists (select from battery_run where device_id = $2 and ended >= $3)",
                )
                .bind(&kind)
                .bind(id)
                .bind(since)
                .bind(ended)
                .bind(Json(run))
                .execute(&app.db)
                .await?;
            }
            *days = all.pop().unwrap_or_default();
        }
        let runs: Vec<Json<Days>> = sqlx::query_scalar("select days from battery_run where type_id = $1 order by ended desc limit $2")
            .bind(&kind)
            .bind(TEACHERS)
            .fetch_all(&app.db)
            .await?;
        let runs: Vec<Days> = runs.into_iter().map(|r| r.0).collect();
        let learned = model::learn(&runs, general.as_ref()).filter(|_| !battery.chemistry.flat());
        let told = learned.as_ref().map(|curve| json!({ "curve": curve, "batteries": runs.len(), "at": now }));
        sqlx::query("update device_type set learned = $2 where id = $1").bind(&kind).bind(told).execute(&app.db).await?;
        let own = if battery.curve.is_some() { "given_curve" } else { "general_curve" };
        let curve = learned.map(|c| (c, "learned_curve")).or_else(|| general.map(|c| (c, own)));

        let (nothing, mut ids, mut states) = (Days::new(), Vec::new(), Vec::new());
        for id in volts.keys().chain(used.keys().filter(|id| !volts.contains_key(*id))) {
            let of = |m: &BTreeMap<String, Days>| m.get(id).unwrap_or(&nothing).clone();
            if let Some(s) = state(&battery, curve.as_ref(), &of(&volts), &of(&used)) {
                ids.push(id.clone());
                states.push(s);
            }
        }
        // A forecast of more than a hundred years is only "long".
        let ends = |f: fn(&model::Forecast) -> Option<f64>| {
            let day = |s: &State| Some(crate::metrics::date(s.last + f(s.forecast.as_ref()?)?.min(36_500.0) as u32));
            states.iter().map(day).collect::<Vec<Option<NaiveDate>>>()
        };
        let value = |f: fn(&model::Forecast) -> Option<f64>| states.iter().map(|s| f(s.forecast.as_ref()?)).collect::<Vec<Option<f64>>>();
        sqlx::query(
            "insert into battery select x.id, $2, x.since, x.last_day, x.basis, x.unknown, x.charge_left, x.per_day, x.before, x.likely, x.earliest, x.latest
             from unnest($1::text[], $3::date[], $4::date[], $5::text[], $6::text[], $7::float8[], $8::float8[], $9::float8[], $10::date[],
                         $11::date[], $12::date[]) x(id, since, last_day, basis, unknown, charge_left, per_day, before, likely, earliest, latest)
             join device d on d.id = x.id
             on conflict (device_id) do update set at = excluded.at, since = excluded.since, last_day = excluded.last_day, basis = excluded.basis,
                 unknown = excluded.unknown, charge_left = excluded.charge_left, per_day = excluded.per_day,
                 per_day_before = excluded.per_day_before, empty_likely = excluded.empty_likely,
                 empty_earliest = excluded.empty_earliest, empty_latest = excluded.empty_latest",
        )
        .bind(ids)
        .bind(now)
        .bind(states.iter().map(|s| crate::metrics::date(s.since)).collect::<Vec<_>>())
        .bind(states.iter().map(|s| crate::metrics::date(s.last)).collect::<Vec<_>>())
        .bind(states.iter().map(|s| s.basis).collect::<Vec<_>>())
        .bind(states.iter().map(|s| s.unknown).collect::<Vec<_>>())
        .bind(value(|f| Some(f.left)))
        .bind(value(|f| f.per_day))
        .bind(value(|f| f.per_day_before))
        .bind(ends(|f| f.likely))
        .bind(ends(|f| f.earliest))
        .bind(ends(|f| f.latest))
        .execute(&app.db)
        .await?;
    }
    Ok(())
}

/// The battery of a device in the field. Without any reading only the first fields and the reason are there.
#[derive(sqlx::FromRow)]
pub struct Known {
    pub id: String,
    pub type_id: String,
    pub chemistry: Option<String>,
    pub capacity: Option<f64>,
    pub since: Option<NaiveDate>,
    pub last_day: Option<NaiveDate>,
    pub basis: Option<String>,
    pub unknown: Option<String>,
    pub charge_left: Option<f64>,
    pub per_day: Option<f64>,
    pub per_day_before: Option<f64>,
    pub empty_likely: Option<NaiveDate>,
    pub empty_earliest: Option<NaiveDate>,
    pub empty_latest: Option<NaiveDate>,
}

impl Known {
    pub fn counted(&self) -> bool {
        self.basis.as_deref() == Some(COUNTER)
    }

    /// Days to the likely end, if the end may come within the time.
    pub fn ends_within(&self, today: NaiveDate, days: i64) -> Option<i64> {
        let likely = self.empty_likely?;
        (self.empty_earliest.unwrap_or(likely) <= today + Duration::days(days)).then(|| (likely - today).num_days())
    }

    /// The device may have stopped for lack of charge by this day.
    pub fn may_be_empty(&self, day: NaiveDate) -> bool {
        self.charge_left.is_some_and(|c| c <= 5.0) || self.empty_earliest.is_some_and(|e| e <= day)
    }

    pub fn json(&self, today: NaiveDate) -> Value {
        let mah = self.per_day.zip(self.capacity).map(|(p, c)| p * c / 100.0);
        let tenth = |x: Option<f64>| json!(x.map(|x| (x * 10.0).round() / 10.0));
        json!({
            "chemistry": self.chemistry, "in_use_since": self.since, "last_reading": self.last_day, "from": self.basis,
            "not_known_because": self.unknown,
            "percent_left": tenth(self.charge_left), "percent_per_day": round(self.per_day),
            "percent_per_day_before": round(self.per_day_before),
            "mah_per_day": round(mah), "mean_current_ua": tenth(mah.map(|m| m / 24.0 * 1000.0)),
            "empty": { "likely": self.empty_likely, "earliest": self.empty_earliest, "latest": self.empty_latest,
                       "likely_in_days": self.empty_likely.map(|e| (e - today).num_days()) },
        })
    }
}

/// The batteries in the field in an area, or of one device.
pub async fn states(app: &App, top: i64, area: Option<i64>, one: Option<&str>) -> Result<Vec<Known>> {
    Ok(sqlx::query_as(
        "select d.id, d.type_id, t.battery->>'chemistry' chemistry, (t.battery->'capacity_mah')::float8 capacity, b.since, b.last_day,
                b.basis, case when b.device_id is null then 'no reading yet' else b.unknown end \"unknown\", b.charge_left, b.per_day,
                b.per_day_before, b.empty_likely, b.empty_earliest, b.empty_latest
         from device d join device_type t on t.id = d.type_id left join battery b on b.device_id = d.id
         where t.battery is not null and d.life in ('installed', 'in_use') and d.area_id in (select below($1))
           and ($2::bigint is null or d.area_id in (select below($2))) and ($3::text is null or d.id = $3)
         order by b.empty_likely nulls last, d.id",
    )
    .bind(top)
    .bind(area)
    .bind(one)
    .fetch_all(&app.db)
    .await?)
}

/// The usual use of each type in percent a day, by whether the devices count it themselves. From the whole fleet.
pub async fn usual(app: &App) -> Result<BTreeMap<(String, bool), f64>> {
    let rows: Vec<(String, bool, f64)> = sqlx::query_as(
        "select d.type_id, b.basis = $1, percentile_cont(0.5) within group (order by b.per_day)
         from battery b join device d on d.id = b.device_id
         where b.per_day > 0 and d.life in ('installed', 'in_use') group by 1, 2 having count(*) >= $2",
    )
    .bind(COUNTER)
    .bind(COMPANY as i64)
    .fetch_all(&app.db)
    .await?;
    Ok(rows.into_iter().map(|(kind, counted, p)| ((kind, counted), p)).collect())
}

/// The batteries of an area in a few figures.
pub async fn figures(app: &App, top: i64, area: Option<i64>, today: NaiveDate) -> Result<Value> {
    let all = states(app, top, area, None).await?;
    let ends = |days: i64| all.iter().filter(|b| b.ends_within(today, days).is_some()).count();
    let days = sorted(all.iter().filter_map(|b| Some((b.empty_likely? - today).num_days() as f64)));
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    all.iter().filter_map(|b| b.unknown.as_deref()).for_each(|u| *why.entry(u).or_default() += 1);
    Ok(json!({
        "counted": all.len(), "not_known": why.values().sum::<usize>(), "not_known_because": why,
        "may_end_in_30_days": ends(30), "may_end_in_90_days": ends(90),
        "median_days_left": at(&days, 0.5), "worst_tenth_days_left": at(&days, 0.1),
    }))
}
