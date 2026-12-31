// SPDX-License-Identifier: Apache-2.0
//! How the fleet has done: figures for a period, and findings that name what to look at and why.
use crate::{app::*, auth::*, battery, error::*};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use fleetcraft_model::{Connection, Counts, Day};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::collections::{BTreeMap, BTreeSet};

/// A sensor below this delivery has a poor link.
const POOR: f64 = 0.90;
const GOOD: f64 = 0.99;
/// Fewer transmissions than this in the period say nothing about a link.
const ENOUGH: i64 = 50;
/// A fall of delivery this large, from the first three quarters of the period to the last, is a change for the worse.
const FALL: f64 = 0.05;
/// A hub that hears this much less of its sensors than before has something wrong with its radio or antenna.
const HUB_FALL: f64 = 0.20;
/// A hub that hears this share of what is heard of a sensor could do alone.
const ABLE: f64 = 0.5;
const REPEATS: usize = 3;
const HUB_UP: f64 = 0.99;
/// An alarm that was over in this time could have waited.
const SHORT_MIN: i64 = 10;

/// Use of this many times the usual is worth a look. A voltage tells the use so roughly that it needs more.
fn much(basis: Option<&str>) -> f64 {
    if basis == Some(battery::COUNTER) { 1.5 } else { 2.5 }
}

pub(crate) fn date(d: Day) -> NaiveDate {
    DateTime::<Utc>::UNIX_EPOCH.date_naive() + Duration::days(d.into())
}

/// Adds what has been counted to the days it belongs to.
pub async fn store(tx: &mut PgConnection, c: &Counts) -> Result<()> {
    // A device that has been removed since is left out, not an error.
    let n = |f: fn(&fleetcraft_model::SensorDay) -> u32| c.sensors.values().map(|v| i64::from(f(v))).collect::<Vec<_>>();
    sqlx::query(
        "insert into sensor_day select x.* from unnest($1::text[], $2::date[], $3::bigint[], $4::bigint[], $5::bigint[], $6::bigint[], $7::bigint[])
             x(id, day, heard, lost, blind, gaps, longest) join device d on d.id = x.id
         on conflict (device_id, day) do update set heard = sensor_day.heard + excluded.heard, lost = sensor_day.lost + excluded.lost,
             blind = sensor_day.blind + excluded.blind, gaps = sensor_day.gaps + excluded.gaps,
             longest = greatest(sensor_day.longest, excluded.longest)",
    )
    .bind(c.sensors.keys().map(|k| k.0.clone()).collect::<Vec<_>>())
    .bind(c.sensors.keys().map(|k| date(k.1)).collect::<Vec<_>>())
    .bind(n(|v| v.heard))
    .bind(n(|v| v.lost))
    .bind(n(|v| v.blind))
    .bind(n(|v| v.gaps))
    .bind(n(|v| v.longest))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into link_day select x.* from unnest($1::text[], $2::text[], $3::date[], $4::bigint[], $5::float8[], $6::bigint[])
             x(id, hub, day, heard, rssi_sum, rssi_count) join device d on d.id = x.id join device h on h.id = x.hub
         on conflict (device_id, hub_id, day) do update set heard = link_day.heard + excluded.heard,
             rssi_sum = link_day.rssi_sum + excluded.rssi_sum, rssi_count = link_day.rssi_count + excluded.rssi_count",
    )
    .bind(c.links.keys().map(|k| k.0.clone()).collect::<Vec<_>>())
    .bind(c.links.keys().map(|k| k.1.clone()).collect::<Vec<_>>())
    .bind(c.links.keys().map(|k| date(k.2)).collect::<Vec<_>>())
    .bind(c.links.values().map(|v| i64::from(v.heard)).collect::<Vec<_>>())
    .bind(c.links.values().map(|v| v.rssi_sum).collect::<Vec<_>>())
    .bind(c.links.values().map(|v| i64::from(v.rssi_count)).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into hub_day select x.* from unnest($1::text[], $2::date[], $3::bigint[], $4::bigint[], $5::bigint[])
             x(id, day, up_ms, down_ms, breaks) join device d on d.id = x.id
         on conflict (device_id, day) do update set up_ms = hub_day.up_ms + excluded.up_ms,
             down_ms = hub_day.down_ms + excluded.down_ms, breaks = hub_day.breaks + excluded.breaks",
    )
    .bind(c.hubs.keys().map(|k| k.0.clone()).collect::<Vec<_>>())
    .bind(c.hubs.keys().map(|k| date(k.1)).collect::<Vec<_>>())
    .bind(c.hubs.values().map(|v| v.up_ms as i64).collect::<Vec<_>>())
    .bind(c.hubs.values().map(|v| v.down_ms as i64).collect::<Vec<_>>())
    .bind(c.hubs.values().map(|v| i64::from(v.breaks)).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into battery_day select x.* from unnest($1::text[], $2::date[], $3::float8[], $4::bigint[], $5::float8[])
             x(id, day, mv_sum, mv_count, used) join device d on d.id = x.id
         on conflict (device_id, day) do update set mv_sum = battery_day.mv_sum + excluded.mv_sum,
             mv_count = battery_day.mv_count + excluded.mv_count, used_mah = greatest(battery_day.used_mah, excluded.used_mah)",
    )
    .bind(c.batteries.keys().map(|k| k.0.clone()).collect::<Vec<_>>())
    .bind(c.batteries.keys().map(|k| date(k.1)).collect::<Vec<_>>())
    .bind(c.batteries.values().map(|v| v.mv_sum).collect::<Vec<_>>())
    .bind(c.batteries.values().map(|v| i64::from(v.mv_count)).collect::<Vec<_>>())
    .bind(c.batteries.values().map(|v| v.used_mah).collect::<Vec<_>>())
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub area: Option<i64>,
    /// Days back from today, today included.
    pub days: Option<i64>,
}

pub(crate) struct Span {
    now: DateTime<Utc>,
    days: i64,
    before: NaiveDate,
    from: NaiveDate,
    /// The last quarter of the period, compared with what was before it.
    lately: NaiveDate,
}

impl Span {
    pub(crate) fn new(app: &App, days: Option<i64>, usual: i64) -> Self {
        let (now, days) = (app.now(), days.unwrap_or(usual).clamp(1, 366));
        let today = now.date_naive();
        let from = today - Duration::days(days - 1);
        Self { now, days, before: from - Duration::days(days), from, lately: today - Duration::days((days / 4).max(1) - 1) }
    }

    fn start(&self) -> DateTime<Utc> {
        self.from.and_time(chrono::NaiveTime::MIN).and_utc()
    }
}

struct Link {
    hub: String,
    heard: i64,
    lately: i64,
    /// In the caller's area. Others count, but are not named.
    mine: bool,
}

#[derive(Default)]
struct Sensor {
    heard: i64,
    lost: i64,
    blind: i64,
    gaps: i64,
    longest: i64,
    was: (i64, i64),
    lately: (i64, i64),
    hubs: Vec<Link>,
}

fn part(a: i64, b: i64) -> Option<f64> {
    (a + b > 0).then(|| a as f64 / (a + b) as f64)
}

/// To four decimals: more would claim to know more than is known.
pub(crate) fn round(x: Option<f64>) -> Value {
    json!(x.map(|x| (x * 1e4).round() / 1e4))
}

impl Sensor {
    /// The share of transmissions that arrived, of those that somebody listened for.
    fn delivery(&self) -> Option<f64> {
        part(self.heard, self.lost)
    }

    fn share(&self, heard: i64) -> f64 {
        heard as f64 / self.heard.max(1) as f64
    }

    fn json(&self) -> Value {
        json!({
            "delivery": round(self.delivery()), "heard": self.heard, "lost": self.lost, "nobody_listening": self.blind,
            "gaps": self.gaps, "longest_gap": self.longest,
        })
    }
}

#[derive(Default)]
struct Hub {
    up: i64,
    down: i64,
    breaks: i64,
}

impl Hub {
    fn json(&self) -> Value {
        json!({ "up": round(part(self.up, self.down)), "down_h": round(Some(self.down as f64 / 3.6e6)), "breaks": self.breaks })
    }
}

struct Figures {
    sensors: BTreeMap<String, Sensor>,
    hubs: BTreeMap<String, Hub>,
    at: Option<DateTime<Utc>>,
}

/// The counts of the devices in an area, or of one device, with the silences that go on now.
async fn figures(app: &App, top: i64, area: Option<i64>, one: Option<&str>, links: bool, s: &Span) -> Result<Figures> {
    const HERE: &str = "select id from device where area_id in (select below($1)) and ($2::bigint is null or area_id in (select below($2)))
                        and ($3::text is null or id = $3)";
    let at = sqlx::query_scalar("select at from snapshot").fetch_optional(&app.db).await?.flatten();
    let rows: Vec<(String, i64, i64, i64, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select device_id, (sum(heard) filter (where day >= $5))::bigint, (sum(lost) filter (where day >= $5))::bigint,
                (sum(blind) filter (where day >= $5))::bigint, (sum(gaps) filter (where day >= $5))::bigint,
                (max(longest) filter (where day >= $5))::bigint,
                coalesce(sum(heard) filter (where day < $5), 0)::bigint, coalesce(sum(lost) filter (where day < $5), 0)::bigint,
                coalesce(sum(heard) filter (where day >= $6), 0)::bigint, coalesce(sum(lost) filter (where day >= $6), 0)::bigint
         from sensor_day where device_id in ({HERE}) and day >= $4
         group by device_id having bool_or(day >= $5)"
    )))
    .bind(top)
    .bind(area)
    .bind(one)
    .bind(s.before)
    .bind(s.from)
    .bind(s.lately)
    .fetch_all(&app.db)
    .await?;
    let mut sensors: BTreeMap<String, Sensor> = rows
        .into_iter()
        .map(|(id, heard, lost, blind, gaps, longest, h0, l0, h1, l1)| {
            (id, Sensor { heard, lost, blind, gaps, longest, was: (h0, l0), lately: (h1, l1), hubs: Vec::new() })
        })
        .collect();
    let rows: Vec<(String, String, i64, i64, bool)> = if links {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "select device_id, hub_id, sum(heard)::bigint, coalesce(sum(heard) filter (where day >= $5), 0)::bigint,
                    hub_id in (select id from device where area_id in (select below($1)))
             from link_day where device_id in ({HERE}) and day >= $4 group by device_id, hub_id order by 3 desc"
        )))
        .bind(top)
        .bind(area)
        .bind(one)
        .bind(s.from)
        .bind(s.lately)
        .fetch_all(&app.db)
        .await?
    } else {
        Vec::new()
    };
    for (id, hub, heard, lately, mine) in rows {
        if let Some(x) = sensors.get_mut(&id) {
            x.hubs.push(Link { hub, heard, lately, mine });
        }
    }
    let rows: Vec<(String, i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select device_id, sum(up_ms)::bigint, sum(down_ms)::bigint, sum(breaks)::bigint
         from hub_day where device_id in ({HERE}) and day >= $4 group by device_id"
    )))
    .bind(top)
    .bind(area)
    .bind(one)
    .bind(s.from)
    .fetch_all(&app.db)
    .await?;
    let mut hubs: BTreeMap<String, Hub> =
        rows.into_iter().map(|(id, up, down, breaks)| (id, Hub { up, down, breaks })).collect();

    // The counts know a silence only when it has ended. One that goes on is added here. A device that has been silent
    // for the whole period has no counts at all, and is the one that matters most.
    let here: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(HERE)).bind(top).bind(area).bind(one).fetch_all(&app.db).await?;
    let (now, start) = (millis(s.now), millis(s.start()));
    let live = app.live.lock().await;
    for id in here {
        let Some(last) = live.fleet.last_heard(&id) else { continue };
        let silent = now.saturating_sub(last.max(start));
        let state = live.fleet.connection(&id, now);
        let is_hub = live.fleet.is_hub(&id);
        if is_hub && state == Some(Connection::Offline) {
            let h = hubs.entry(id.clone()).or_default();
            h.down += silent as i64;
            h.breaks += 1;
        }
        let Some(interval) = live.fleet.sensor_interval(&id) else { continue };
        let missing = (silent / interval.max(1)) as i64;
        let state = if is_hub { live.fleet.sensor_connection(&id, now) } else { state };
        match state {
            Some(Connection::Offline | Connection::Late) => {
                let x = sensors.entry(id).or_default();
                x.lost += missing;
                x.lately.1 += missing;
                x.gaps += 1;
                x.longest = x.longest.max(missing);
            }
            Some(Connection::Unknown) => sensors.entry(id).or_default().blind += missing,
            _ => {}
        }
    }
    Ok(Figures { sensors, hubs, at })
}

type AlarmRow = (String, String, DateTime<Utc>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

async fn alarms(app: &App, top: i64, area: Option<i64>, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<AlarmRow>> {
    Ok(sqlx::query_as(
        "select kind, object, raised, acknowledged, ended from alarm
         where area_id in (select below($1)) and ($2::bigint is null or area_id in (select below($2))) and raised >= $3 and raised < $4",
    )
    .bind(top)
    .bind(area)
    .bind(from)
    .bind(to)
    .fetch_all(&app.db)
    .await?)
}

/// The value below which `p` of the sorted values lie.
pub(crate) fn at(sorted: &[f64], p: f64) -> Option<f64> {
    sorted.get(((sorted.len().max(1) - 1) as f64 * p).round() as usize).copied()
}

pub(crate) fn sorted(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    v
}

fn minutes(times: impl Iterator<Item = Duration>) -> Value {
    round(at(&sorted(times.map(|d| d.num_seconds() as f64 / 60.0)), 0.5))
}

/// The state of the fleet over a period in a few figures, with the period before it for comparison.
pub async fn fleet(app: &App, c: &Caller, p: Period) -> Result<Value> {
    c.need(Role::Viewer)?;
    let s = Span::new(app, p.days, 30);
    let f = figures(app, c.area, p.area, None, false, &s).await?;
    let start = s.start();
    let now = alarms(app, c.area, p.area, start, s.now).await?;
    let was = alarms(app, c.area, p.area, start - Duration::days(s.days), start).await?;

    let known: Vec<&Sensor> = f.sensors.values().filter(|x| x.heard + x.lost >= ENOUGH).collect();
    let d = sorted(known.iter().filter_map(|x| x.delivery()));
    let share = |n: usize| round((!d.is_empty()).then_some(n as f64 / d.len() as f64));
    let sum = |g: fn(&Sensor) -> i64| f.sensors.values().map(g).sum::<i64>();
    let (heard, lost, blind) = (sum(|x| x.heard), sum(|x| x.lost), sum(|x| x.blind));
    let up = |g: fn(&Hub) -> i64| f.hubs.values().map(g).sum::<i64>();

    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut objects: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (kind, object, ..) in &now {
        *kinds.entry(kind).or_default() += 1;
        *objects.entry((kind, object)).or_default() += 1;
    }
    let mut most: Vec<_> = objects.into_iter().collect();
    most.sort_by_key(|m| std::cmp::Reverse(m.1));
    let short = now.iter().filter(|a| a.4.is_some_and(|e| e - a.2 < Duration::minutes(SHORT_MIN))).count();
    let devices = f.sensors.keys().chain(f.hubs.keys()).collect::<BTreeSet<_>>().len();
    let per_100 = |n: usize| round((devices > 0).then_some(n as f64 * 100.0 / devices as f64 * 30.0 / s.days as f64));

    Ok(json!({
        "from": s.from, "days": s.days, "counted_until": f.at,
        "sensors": {
            "counted": d.len(),
            "delivery": round(part(heard, lost)),
            "delivery_before": round(part(sum(|x| x.was.0), sum(|x| x.was.1))),
            "somebody_listening": round(part(heard + lost, blind)),
            "median": round(at(&d, 0.5)), "worst_tenth_below": round(at(&d, 0.1)),
            "share_at_least_99_percent": share(d.iter().filter(|x| **x >= GOOD).count()),
            "share_below_90_percent": share(d.iter().filter(|x| **x < POOR).count()),
        },
        "batteries": battery::figures(app, c.area, p.area, s.now.date_naive()).await?,
        "hubs": { "counted": f.hubs.len(), "up": round(part(up(|h| h.up), up(|h| h.down))), "breaks": up(|h| h.breaks) },
        "alarms": {
            "raised": now.len(), "raised_before": was.len(), "by_kind": kinds,
            "per_100_devices_in_30_days": per_100(now.len()),
            "over_in_10_min": short,
            "never_acknowledged": now.iter().filter(|a| a.3.is_none()).count(),
            "median_min_to_acknowledge": minutes(now.iter().filter_map(|a| Some(a.3? - a.2))),
            "median_min_to_end": minutes(now.iter().filter_map(|a| Some(a.4? - a.2))),
            "most": most.iter().take(10).map(|((k, o), n)| json!({ "kind": k, "object": o, "times": n })).collect::<Vec<_>>(),
        },
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub area: Option<i64>,
    pub days: Option<i64>,
    pub limit: Option<usize>,
}

/// What to look at, the most important first. Each finding has its figures and a proposal; none of them changes anything.
pub async fn findings(app: &App, c: &Caller, p: Search) -> Result<Value> {
    c.need(Role::Viewer)?;
    let s = Span::new(app, p.days, 14);
    let (at, found) = found(app, c, p.area, &s, 30).await?;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    found.iter().for_each(|v| *kinds.entry(v["finding"].as_str().unwrap_or_default().into()).or_default() += 1);
    let all = found.len();
    let shown: Vec<Value> = found.into_iter().take(p.limit.unwrap_or(50).clamp(1, 1000)).collect();
    Ok(json!({ "from": s.from, "days": s.days, "counted_until": at, "count": all, "by_kind": kinds, "findings": shown }))
}

/// Every finding of the period, the most important first, with the batteries that may end in `ahead` days.
pub(crate) async fn found(app: &App, c: &Caller, area: Option<i64>, s: &Span, ahead: i64) -> Result<(Option<DateTime<Utc>>, Vec<Value>)> {
    let f = figures(app, c.area, area, None, true, s).await?;
    let mut found: Vec<(f64, Value)> = Vec::new();
    let mut add = |weight: f64, kind: &str, device: &str, figures: Value, look: &str| {
        found.push((weight, json!({ "finding": kind, "device": device, "figures": figures, "proposal": look })));
    };

    let mut alone: BTreeMap<&str, u32> = BTreeMap::new();
    let mut hears: BTreeMap<&str, (f64, f64, u32)> = BTreeMap::new();
    for (id, x) in &f.sensors {
        let Some(delivery) = x.delivery().filter(|_| x.heard + x.lost >= ENOUGH) else { continue };
        let earlier = part(x.heard - x.lately.0, (x.lost - x.lately.1).max(0)).filter(|_| x.heard - x.lately.0 >= ENOUGH);
        let lately = part(x.lately.0, x.lately.1).filter(|_| x.lately.0 + x.lately.1 >= ENOUGH);
        let mut figures = x.json();
        figures["best_hub"] = json!(x.hubs.first().filter(|h| h.mine).map(|h| json!({ "hub": h.hub, "share": round(Some(x.share(h.heard))) })));
        match (earlier, lately) {
            (Some(e), Some(l)) if e - l >= FALL => {
                figures["delivery_earlier"] = round(earlier);
                figures["delivery_lately"] = round(lately);
                add(2.0 + e - l, "getting_worse", id, figures, "Something changed: battery, an obstacle, a moved device, or its hub.");
            }
            _ if delivery < POOR => {
                add(1.0 + POOR - delivery, "poor_link", id, figures, "Move the sensor or a hub, or add a hub near it.");
            }
            _ => {}
        }
        let able: Vec<_> = x.hubs.iter().filter(|h| x.share(h.heard) >= ABLE).collect();
        if let [h] = able[..] {
            *alone.entry(&h.hub).or_default() += u32::from(h.mine);
        }
        let (h0, h1) = (x.heard - x.lately.0, x.lately.0);
        for h in x.hubs.iter().filter(|h| h.mine && h0 >= ENOUGH && h1 >= ENOUGH) {
            let before = (h.heard - h.lately) as f64 / h0 as f64;
            if before >= ABLE {
                let e = hears.entry(&h.hub).or_default();
                *e = (e.0 + before, e.1 + h.lately as f64 / h1 as f64, e.2 + 1);
            }
        }
    }
    for (hub, (before, lately, n)) in hears {
        let (before, lately) = (before / f64::from(n), lately / f64::from(n));
        // One sensor may have moved. Three that fade together share the hub.
        if n >= 3 && before - lately >= HUB_FALL {
            let figures = json!({ "sensors": n, "share_heard_earlier": round(Some(before)), "share_heard_lately": round(Some(lately)) });
            add(4.0 + before - lately, "hub_hears_worse", hub, figures, "Check the antenna, its cable, and what has been put near the hub.");
        }
    }
    for (id, h) in &f.hubs {
        let up = part(h.up, h.down).unwrap_or(1.0);
        if up < HUB_UP || h.breaks as usize >= REPEATS {
            let mut figures = h.json();
            let n = alone.get(id.as_str()).copied().unwrap_or(0);
            figures["sensors_only_it_hears_well"] = json!(n);
            add(3.0 + 1.0 - up, "unsteady_hub", id, figures, "Check power and uplink. A second hub in range would cover its breaks.");
        }
    }
    for (hub, n) in alone.iter().filter(|a| *a.1 >= 5) {
        let figures = json!({ "sensors_only_it_hears_well": n });
        add(0.5 + f64::from(*n) / 1e6, "no_spare_hub", hub, figures, "If this hub stops, these go unknown. Add a hub if they matter.");
    }
    let mut times: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (kind, object, ..) in alarms(app, c.area, area, s.start(), s.now).await? {
        *times.entry((kind, object)).or_default() += 1;
    }
    for ((kind, object), n) in times.into_iter().filter(|(k, n)| k.0 == "sensor_offline" && *n >= REPEATS) {
        add(1.5 + n as f64 / 1e6, "alarm_repeats", &object, json!({ "alarm": kind, "times": n }), "Mend the cause once instead of answering each time.");
    }
    let today = s.now.date_naive();
    let usual = battery::usual(app).await?;
    for b in battery::states(app, c.area, area, None).await? {
        let limit = much(b.basis.as_deref());
        let more = b.per_day.zip(usual.get(&(b.type_id.clone(), b.counted()))).map(|(p, u)| p / u);
        let grown = b.per_day.zip(b.per_day_before).map(|(p, was)| p / was);
        if let Some(days) = b.ends_within(today, ahead) {
            let look = "Take a new battery along on a trip before the earliest day.";
            add(3.5 - days.clamp(0, 366) as f64 / 366.0, "battery_ends", &b.id, b.json(today), look);
        }
        let mut figures = b.json(today);
        if let Some(more) = more.filter(|m| *m >= limit) {
            figures["times_the_usual_of_its_type"] = round(Some(more));
            add(1.8 + more / 1e4, "uses_more_than_others", &b.id, figures, "Compare its link, settings and version with the others; look for moisture.");
        } else if let Some(grown) = grown.filter(|g| *g >= limit) {
            figures["times_its_own_use_before"] = round(Some(grown));
            add(1.7 + grown / 1e4, "uses_more_than_before", &b.id, figures, "What changed: version, settings, hub, or the weather?");
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok((f.at, found.into_iter().map(|x| x.1).collect()))
}

/// One device over the period, and day by day.
pub async fn device(app: &App, c: &Caller, id: &str, days: Option<i64>) -> Result<Value> {
    c.need(Role::Viewer)?;
    let area: Option<i64> = sqlx::query_scalar("select area_id from device where id = $1").bind(id).fetch_optional(&app.db).await?;
    let area = area.ok_or_else(|| Error::not_found("device"))?;
    c.reach(&app.db, area, "device").await?;
    let s = Span::new(app, days, 30);
    let f = figures(app, c.area, None, Some(id), true, &s).await?;
    let mut answer = json!({ "id": id, "from": s.from, "days": s.days, "counted_until": f.at });
    if let Some(x) = f.sensors.get(id) {
        answer["sensor"] = x.json();
        answer["sensor"]["delivery_before"] = round(part(x.was.0, x.was.1));
        let hubs = x.hubs.iter().filter(|h| h.mine);
        answer["sensor"]["hubs"] = hubs.map(|h| json!({ "hub": h.hub, "share_of_heard": round(Some(x.share(h.heard))) })).collect();
        let rows: Vec<(NaiveDate, i64, i64, i64, i64)> = sqlx::query_as(
            "select day, heard, lost, blind, longest from sensor_day where device_id = $1 and day >= $2 order by day",
        )
        .bind(id)
        .bind(s.from)
        .fetch_all(&app.db)
        .await?;
        let row = |(day, heard, lost, blind, longest): (NaiveDate, i64, i64, i64, i64)| {
            json!({ "day": day, "delivery": round(part(heard, lost)), "heard": heard, "lost": lost, "nobody_listening": blind, "longest_gap": longest })
        };
        answer["sensor"]["by_day"] = rows.into_iter().map(row).collect();
    }
    if let Some(h) = f.hubs.get(id) {
        answer["hub"] = h.json();
        let rows: Vec<(NaiveDate, i64, i64, i64)> =
            sqlx::query_as("select day, up_ms, down_ms, breaks from hub_day where device_id = $1 and day >= $2 order by day")
                .bind(id)
                .bind(s.from)
                .fetch_all(&app.db)
                .await?;
        let row = |(day, up, down, breaks): (NaiveDate, i64, i64, i64)| json!({ "day": day, "up": round(part(up, down)), "breaks": breaks });
        answer["hub"]["by_day"] = rows.into_iter().map(row).collect();
    }
    if let Some(b) = battery::states(app, c.area, None, Some(id)).await?.first() {
        answer["battery"] = b.json(s.now.date_naive());
        let rows: Vec<(NaiveDate, Option<f64>, Option<f64>)> = sqlx::query_as(
            "select day, mv_sum / nullif(mv_count, 0), used_mah from battery_day where device_id = $1 and day >= $2 order by day",
        )
        .bind(id)
        .bind(s.from)
        .fetch_all(&app.db)
        .await?;
        answer["battery"]["by_day"] =
            rows.into_iter().map(|(day, mv, used)| json!({ "day": day, "mv": mv.map(f64::round), "charge_used_mah": used })).collect();
    }
    let times: Vec<(String, i64)> = sqlx::query_as(
        "select kind, count(*) from alarm where object = $1 and kind <> 'site_offline' and raised >= $2 group by kind",
    )
    .bind(id)
    .bind(s.start())
    .fetch_all(&app.db)
    .await?;
    answer["alarms"] = times.into_iter().collect::<BTreeMap<_, _>>().into_iter().map(|(k, n)| json!({ "kind": k, "times": n })).collect();
    Ok(answer)
}

/// The state now in the text form that Prometheus reads. Whole fleet only: single devices are asked from the API.
pub async fn prometheus(app: &App, c: &Caller) -> Result<String> {
    let o = crate::ask::overview(app, c).await?;
    let week = fleet(app, c, Period { area: None, days: Some(7) }).await?;
    let newest: Option<DateTime<Utc>> = sqlx::query_scalar("select arrived from event order by seq desc limit 1").fetch_optional(&app.db).await?;
    let mut out = String::from("# HELP fleetcraft_devices Devices in the field by connection state.\n# TYPE fleetcraft_devices gauge\n");
    for (what, group) in [("hub", &o["hubs"]), ("sensor", &o["sensors"])] {
        for state in ["online", "late", "offline", "unknown", "waiting"] {
            out += &format!("fleetcraft_devices{{role=\"{what}\",state=\"{state}\"}} {}\n", group[state].as_i64().unwrap_or(0));
        }
    }
    let seconds = newest.map(|t| json!((app.now() - t).num_seconds())).unwrap_or_default();
    for (name, help, v) in [
        ("alarms_active", "Alarms going on.", &o["alarms"]["active"]),
        ("alarms_not_acknowledged", "Alarms going on that nobody has acknowledged.", &o["alarms"]["not_acknowledged"]),
        ("delivery_ratio_7d", "Share of transmissions that arrived when somebody listened, 7 days.", &week["sensors"]["delivery"]),
        ("listening_ratio_7d", "Share of transmissions that somebody listened for, 7 days.", &week["sensors"]["somebody_listening"]),
        ("hub_up_ratio_7d", "Share of time that hubs were up, 7 days.", &week["hubs"]["up"]),
        ("alarms_raised_7d", "Alarms raised in 7 days.", &week["alarms"]["raised"]),
        ("batteries_not_known", "Batteries whose end cannot be told.", &week["batteries"]["not_known"]),
        ("batteries_ending_30d", "Batteries that may end in 30 days.", &week["batteries"]["may_end_in_30_days"]),
        ("newest_event_age_seconds", "Time since anything arrived.", &seconds),
    ] {
        // What is not known is left out, not given as zero.
        if !v.is_null() {
            out += &format!("# HELP fleetcraft_{name} {help}\n# TYPE fleetcraft_{name} gauge\nfleetcraft_{name} {v}\n");
        }
    }
    Ok(out)
}
