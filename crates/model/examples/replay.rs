// SPDX-License-Identifier: Apache-2.0
//! Runs events recorded in a real network through the connection rules, to see what they would have said.
//!
//! cargo run --release -p fleetcraft-model --example replay -- SENSOR_SECONDS HUB_SECONDS < events.jsonl
//!
//! One event on a line, oldest first, in the form that `POST /api/v1/events` takes. Whatever names itself as a hub in a
//! `heard` or sends a `status` is a hub, everything heard is a sensor. All are taken to be on one site. Prints a line of
//! tab-separated fields when an alarm begins and when it ends: time, begins or ends, alarm. At the end the counts of each
//! sensor, its hubs and each hub.
use fleetcraft_model::{Event, Factors, Fleet, HubDay, SensorDay};
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<u64> = std::env::args().skip(1).map(|a| a.parse()).collect::<Result<_, _>>()?;
    let [sensor, hub] = args[..] else { return Err("give the intervals of the sensors and the hubs in seconds".into()) };
    let step = sensor.min(hub).max(1) * 1000;
    let mut fleet = Fleet::new(Factors::default());
    let (mut known, mut active, mut next) = (BTreeSet::new(), BTreeSet::new(), 0);
    for line in std::io::stdin().lock().lines() {
        let event: Event = serde_json::from_str(&line?)?;
        let (t, heard, by) = match &event {
            Event::Heard { t, device, hub, .. } => (*t, Some(device), hub),
            Event::Status { t, device, .. } => (*t, None, device),
            _ => continue,
        };
        if next == 0 {
            next = t;
        }
        while next < t {
            let present: BTreeSet<_> = fleet.alarms(next).into_iter().collect();
            for a in present.difference(&active) {
                println!("{next}\tbegins\t{}", serde_json::to_string(a)?);
            }
            for a in active.difference(&present) {
                println!("{next}\tends\t{}", serde_json::to_string(a)?);
            }
            active = present;
            next += step;
        }
        if known.insert(by.clone()) {
            fleet.add_hub(by, "site", hub * 1000);
        }
        if let Some(device) = heard.filter(|d| known.insert((*d).clone())) {
            fleet.add_sensor(device, "site", sensor * 1000);
        }
        fleet.apply(&event, t)?;
    }

    let counts = fleet.counts();
    let mut sensors = BTreeMap::new();
    for ((id, _), d) in &counts.sensors {
        let s: &mut SensorDay = sensors.entry(id).or_default();
        s.heard += d.heard;
        s.lost += d.lost;
        s.blind += d.blind;
        s.gaps += d.gaps;
        s.longest = s.longest.max(d.longest);
    }
    let percent = |part: u32, all: u32| 100.0 * f64::from(part) / f64::from(all.max(1));
    for (id, s) in &sensors {
        let SensorDay { heard, lost, blind, gaps, longest } = *s;
        println!(
            "sensor\t{id}\theard {heard}\tlost {lost} ({:.2} %)\tblind {blind}\tgaps {gaps}\tlongest {longest}",
            percent(lost, heard + lost)
        );
        let mut links = BTreeMap::new();
        counts.links.iter().filter(|((s, ..), _)| s == *id).for_each(|((_, hub, _), l)| *links.entry(hub).or_insert(0) += l.heard);
        for (hub, n) in links {
            println!("link\t{id}\t{hub}\t{:.1} % of what was heard", percent(n, heard));
        }
    }
    let mut hubs = BTreeMap::new();
    for ((id, _), d) in &counts.hubs {
        let h: &mut HubDay = hubs.entry(id).or_default();
        h.up_ms += d.up_ms;
        h.down_ms += d.down_ms;
        h.breaks += d.breaks;
    }
    for (id, h) in hubs {
        println!("hub\t{id}\tup {:.1} h\tdown {:.1} h\tbreaks {}", h.up_ms as f64 / 3.6e6, h.down_ms as f64 / 3.6e6, h.breaks);
    }
    Ok(())
}
