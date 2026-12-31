// SPDX-License-Identifier: Apache-2.0
//! Runs events recorded in a real network through the connection rules, to see what they would have said.
//!
//! cargo run --release -p fleetcraft-model --example replay -- SENSOR_SECONDS HUB_SECONDS < events.jsonl
//!
//! One event on a line, oldest first, in the form that `POST /api/v1/events` takes. Whatever names itself as a hub in a
//! `heard` or sends a `status` is a hub, everything heard is a sensor. All are taken to be on one site. Prints a line of
//! tab-separated fields when an alarm begins and when it ends: time, begins or ends, alarm.
use fleetcraft_model::{Event, Factors, Fleet};
use std::collections::BTreeSet;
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
    Ok(())
}
