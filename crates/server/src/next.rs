// SPDX-License-Identifier: Apache-2.0
//! What should be done now? Alarms, findings and battery forecasts as one list, by site, so that one trip does it all.
use crate::{app::*, auth::*, battery, error::*, metrics};
use chrono::{DateTime, Utc};
use fleetcraft_model::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ahead {
    pub area: Option<i64>,
    /// How far ahead the batteries are looked at.
    pub days: Option<i64>,
    /// Sites told in full. The rest are only named.
    pub limit: Option<usize>,
}

/// A battery is changed on a trip that is made anyway if it is likely to end within this many times the usual look ahead.
const WHILE_THERE: i64 = 3;
/// A battery likely to end this soon does not wait for the next trip.
const SOON: i64 = 7;
/// An answer must fit in the head of a person and an AI: so many tasks of each site, all of them when one area is asked.
const TASKS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum When {
    Now,
    ThisWeek,
    NextTrip,
    /// Not worth a trip, but worth doing on one.
    WhileThere,
    /// To look into or plan without going anywhere.
    AtDesk,
}

impl When {
    fn name(self) -> &'static str {
        match self {
            Self::Now => "now",
            Self::ThisWeek => "this_week",
            Self::NextTrip => "next_trip",
            Self::WhileThere => "while_there",
            Self::AtDesk => "at_desk",
        }
    }
}

struct Task {
    when: When,
    todo: String,
    reasons: Vec<Value>,
    battery: bool,
    /// Sensors that nobody hears because of this.
    silenced: i32,
    acknowledged_by: Option<String>,
}

/// The device, or None for the site itself.
type Who = Option<String>;

#[derive(sqlx::FromRow)]
struct Spot {
    id: String,
    type_id: String,
    area_id: i64,
    place: Option<i64>,
    place_name: Option<String>,
    directions: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    chemistry: Option<String>,
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

pub async fn next(app: &App, c: &Caller, p: Ahead) -> Result<Value> {
    c.need(Role::Viewer)?;
    let (now, ahead) = (app.now(), p.days.unwrap_or(30).clamp(1, 366));
    let today = now.date_naive();
    let spots: Vec<Spot> = sqlx::query_as(
        "select d.id, d.type_id, d.area_id, p.id place, p.name place_name, p.directions, p.lat, p.lon, t.battery->>'chemistry' chemistry
         from device d join device_type t on t.id = d.type_id
         left join placement l on l.device_id = d.id and l.until is null left join place p on p.id = l.place_id
         where d.life in ('installed', 'in_use') and d.area_id in (select below($1)) and ($2::bigint is null or d.area_id in (select below($2)))",
    )
    .bind(c.area)
    .bind(p.area)
    .fetch_all(&app.db)
    .await?;
    let spots: BTreeMap<&str, &Spot> = spots.iter().map(|s| (s.id.as_str(), s)).collect();
    let areas: Vec<(i64, Option<i64>, String, bool)> =
        sqlx::query_as("select id, parent_id, name, site from area where id in (select below($1))").bind(c.area).fetch_all(&app.db).await?;
    let areas: BTreeMap<i64, (Option<i64>, String, bool)> = areas.into_iter().map(|a| (a.0, (a.1, a.2, a.3))).collect();
    // The nearest site above that the caller may see. Where no site is marked, the area itself.
    let site = |area: i64| {
        let up = |a: &i64| areas.get(a).and_then(|a| a.0).filter(|up| areas.contains_key(up));
        std::iter::successors(Some(area), up).find(|a| areas.get(a).is_some_and(|a| a.2)).unwrap_or(area)
    };

    let mut tasks: BTreeMap<(i64, Who), Task> = BTreeMap::new();
    let mut add = |area: i64, who: Who, t: Task| match tasks.get_mut(&(site(area), who.clone())) {
        None => {
            tasks.insert((site(area), who), t);
        }
        // The most urgent has the say in what to do, of equals the first. The rest adds its reasons.
        Some(old) => {
            if t.when < old.when {
                (old.when, old.todo) = (t.when, t.todo);
            }
            old.battery |= t.battery;
            old.silenced = old.silenced.max(t.silenced);
            old.reasons.extend(t.reasons);
        }
    };

    let batteries: BTreeMap<String, battery::Known> =
        battery::states(app, c.area, p.area, None).await?.into_iter().map(|b| (b.id.clone(), b)).collect();
    let alarms: Vec<(i64, String, String, i64, i32, DateTime<Utc>, Option<String>)> = sqlx::query_as(
        "select id, kind, object, area_id, silenced, raised, acknowledged_by from alarm
         where ended is null and area_id in (select below($1)) and ($2::bigint is null or area_id in (select below($2))) order by raised",
    )
    .bind(c.area)
    .bind(p.area)
    .fetch_all(&app.db)
    .await?;
    let count_alarms = alarms.len();
    let (all_hubs_silent, last_heard) = {
        let live = app.live.lock().await;
        let hubs: Vec<_> = spots.keys().filter(|id| live.fleet.is_hub(id)).collect();
        let silent = hubs.iter().all(|h| live.fleet.connection(h, millis(now)) == Some(Connection::Offline));
        let last: BTreeMap<String, DateTime<Utc>> =
            alarms.iter().filter_map(|a| Some((a.2.clone(), time(live.fleet.last_heard(&a.2)?)?))).collect();
        (hubs.len() >= 2 && silent, last)
    };
    for (id, kind, object, area, silenced, raised, acknowledged_by) in alarms {
        let mut reason = json!({ "alarm": kind, "id": id, "since": raised, "last_heard": last_heard.get(&object) });
        let sensor = kind == "sensor_offline";
        let flat = batteries.get(&object).filter(|b| b.may_be_empty(last_heard.get(&object).unwrap_or(&raised).date_naive()));
        let (when, todo) = match (kind.as_str(), flat) {
            ("site_offline", _) => (When::Now, "The whole site is silent: check its power and uplink from a distance, then go."),
            ("hub_offline", _) if silenced > 0 => (When::Now, "Sensors are unheard because of this hub: check its power and uplink from a distance, then go."),
            ("hub_offline", _) => (When::ThisWeek, "Check the hub's power and uplink from a distance, then go. Other hubs hear its sensors."),
            (_, Some(_)) => (When::ThisWeek, "Change the battery: it had probably run out when the device went silent."),
            _ => (When::ThisWeek, "The sensor has stopped although hubs were listening: take a spare along."),
        };
        // When its end is known, the finding below has the same figures.
        if let Some(b) = flat.filter(|b| b.empty_likely.is_none()) {
            reason["battery"] = b.json(today);
        }
        if silenced > 0 {
            reason["sensors_unheard"] = json!(silenced);
        }
        let who = (kind != "site_offline").then_some(object);
        let task = Task { when, todo: todo.into(), reasons: vec![reason], battery: sensor && flat.is_some(), silenced, acknowledged_by };
        add(area, who, task);
    }

    let period = metrics::Span::new(app, None, 14);
    let (counted_until, found) = metrics::found(app, c, p.area, &period, ahead * WHILE_THERE).await?;
    for f in found {
        let device = f["device"].as_str().unwrap_or_default().to_string();
        let Some(spot) = spots.get(device.as_str()) else { continue };
        let kind = f["finding"].as_str().unwrap_or_default();
        let ends = batteries.get(&device);
        let likely = ends.and_then(|b| b.empty_likely).map(|e| (e - today).num_days());
        let when = match kind {
            "battery_ends" if likely.is_some_and(|l| l <= SOON) => When::ThisWeek,
            "battery_ends" if ends.is_some_and(|b| b.ends_within(today, ahead).is_some()) => When::NextTrip,
            // The earliest end is only a worst case: a battery half full is not changed for its sake.
            "battery_ends" if likely.is_some_and(|l| l > ahead * WHILE_THERE) => continue,
            "battery_ends" => When::WhileThere,
            "hub_hears_worse" => When::ThisWeek,
            "unsteady_hub" if f["figures"]["sensors_only_it_hears_well"].as_u64() > Some(0) => When::ThisWeek,
            "no_spare_hub" | "uses_more_than_others" | "uses_more_than_before" => When::AtDesk,
            _ => When::NextTrip,
        };
        let battery = kind == "battery_ends";
        let todo = if battery { "Change the battery." } else { f["proposal"].as_str().unwrap_or_default() }.to_string();
        let reason = json!({ "finding": kind, "figures": f["figures"] });
        add(spot.area_id, Some(device), Task { when, todo, reasons: vec![reason], battery, silenced: 0, acknowledged_by: None });
    }

    let mut sites: BTreeMap<i64, Vec<(Who, Task)>> = BTreeMap::new();
    for ((site, who), t) in tasks {
        sites.entry(site).or_default().push((who, t));
    }
    // Small things alone are not worth a trip.
    sites.retain(|_, tasks| {
        let trip = tasks.iter().any(|t| t.1.when <= When::NextTrip);
        tasks.retain(|t| trip || t.1.when != When::WhileThere);
        tasks.sort_by_key(|(_, t)| (t.when, t.acknowledged_by.is_some(), -t.silenced));
        !tasks.is_empty()
    });
    let mut sites: Vec<_> = sites.into_iter().collect();
    // What somebody has taken on comes after what nobody has.
    let first = |tasks: &[(Who, Task)]| (tasks[0].1.when, tasks[0].1.acknowledged_by.is_some(), -tasks[0].1.silenced, usize::MAX - tasks.len());
    sites.sort_by_key(|(_, tasks)| first(tasks));

    let name = |id: &i64| areas.get(id).map(|a| a.1.clone());
    let levels = [When::Now, When::ThisWeek, When::NextTrip, When::AtDesk];
    let by_when: BTreeMap<&str, usize> = levels.iter().map(|w| (w.name(), sites.iter().filter(|s| s.1[0].1.when == *w).count())).collect();
    let trips = by_when["now"] + by_when["this_week"] + by_when["next_trip"];
    let mut answer = match sites.first() {
        _ if all_hubs_silent => "Every hub is silent at once. Look first at what they share: the adapter, the network of this server, the operator.".to_string(),
        _ if spots.is_empty() => "There are no devices in the field.".to_string(),
        Some((id, tasks)) if trips > 0 => format!(
            "{} to visit: {} now, {} this week, {} on the next trip. Start with {}: {}",
            count(trips, "site"), by_when["now"], by_when["this_week"], by_when["next_trip"], name(id).unwrap_or_default(), tasks[0].1.todo
        ),
        Some(_) => format!("Nothing needs a visit now. {} to look into from the desk.", count(by_when["at_desk"], "site")),
        None => "Nothing needs doing now.".to_string(),
    };
    let blind: BTreeSet<&str> = batteries.values().filter(|b| b.unknown.is_some()).map(|b| b.id.as_str()).collect();
    if !blind.is_empty() {
        answer += &format!(" The end of {} is not known.", count(blind.len(), "battery").replace("batterys", "batteries"));
    }

    let all = sites.len();
    let most = if p.area.is_some() { usize::MAX } else { TASKS };
    let show = |(id, tasks): (i64, Vec<(Who, Task)>)| {
        let mut take: BTreeMap<String, usize> = BTreeMap::new();
        for (who, t) in &tasks {
            let spot = who.as_deref().and_then(|w| spots.get(w));
            if let Some(s) = spot.filter(|_| t.battery) {
                *take.entry(format!("battery {} for {}", s.chemistry.as_deref().unwrap_or("other"), s.type_id)).or_default() += 1;
            } else if let Some(s) = spot.filter(|_| t.reasons[0]["alarm"].is_string()) {
                *take.entry(format!("spare {}", s.type_id)).or_default() += 1;
            }
        }
        let number = tasks.len();
        let task = |(who, t): (Who, Task)| {
            let s = who.as_deref().and_then(|w| spots.get(w));
            json!({
                "when": t.when.name(), "device": who, "type": s.map(|s| &s.type_id), "place": s.and_then(|s| s.place),
                "place_name": s.and_then(|s| s.place_name.as_ref()), "area_name": s.and_then(|s| name(&s.area_id)),
                "directions": s.and_then(|s| s.directions.as_ref()), "lat": s.and_then(|s| s.lat), "lon": s.and_then(|s| s.lon),
                "do": t.todo, "reasons": t.reasons, "acknowledged_by": t.acknowledged_by,
            })
        };
        json!({
            "area": id, "name": name(&id), "when": tasks[0].1.when.name(), "tasks_in_all": number, "take_along": take,
            "tasks": tasks.into_iter().take(most).map(task).collect::<Vec<_>>(),
        })
    };
    let rest = sites.split_off(p.limit.unwrap_or(5).clamp(1, 1000).min(all));
    let rest: Vec<Value> =
        rest.iter().map(|(id, t)| json!({ "area": id, "name": name(id), "when": t[0].1.when.name(), "tasks_in_all": t.len() })).collect();
    let shown: Vec<Value> = sites.into_iter().map(show).collect();
    Ok(json!({
        "at": now, "answer": answer, "looks_ahead_days": ahead, "counted_until": counted_until, "active_alarms": count_alarms,
        "every_hub_silent": all_hubs_silent, "sites_in_all": all, "sites_by_when": by_when, "sites": shown, "other_sites": rest,
    }))
}
