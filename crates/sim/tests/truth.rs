// SPDX-License-Identifier: Apache-2.0
//! What the model concludes, held against what the simulator knows.
use fleetcraft_model::{Alarm, Connection};
use fleetcraft_sim::{Config, Fault, Sim, HOUR, MINUTE};
use std::collections::{BTreeMap, BTreeSet};

/// Every alarm with the minute it was first raised.
fn alarms(sim: &mut Sim, hours: u64) -> BTreeMap<Alarm, u64> {
    let mut fleet = sim.fleet();
    let mut seen = BTreeMap::new();
    for now in (MINUTE..=hours * HOUR).step_by(MINUTE as usize) {
        for a in sim.run_until(now) {
            fleet.apply(&a.event, a.at).unwrap();
        }
        for a in fleet.alarms(now) {
            seen.entry(a).or_insert(now);
        }
    }
    seen
}

fn lossless(seed: u64) -> Config {
    Config { loss: 0.0, seed, ..Config::default() }
}

#[test]
fn same_seed_same_events() {
    let run = |seed| Sim::new(Config { seed, ..Config::default() }, vec![]).run_until(2 * HOUR);
    assert_eq!(run(7), run(7));
    assert_ne!(run(7), run(8));
}

#[test]
fn healthy_fleet_is_quiet() {
    for seed in 0..5 {
        assert!(alarms(&mut Sim::new(lossless(seed), vec![]), 24).is_empty(), "seed {seed}");
    }
}

#[test]
fn breaks_never_blame_a_living_sensor() {
    for seed in 0..5 {
        let faults = vec![
            Fault::HubPower { hub: 0, from: 3 * HOUR, to: 5 * HOUR },
            Fault::Uplink { site: 1, from: 9 * HOUR, to: 12 * HOUR },
        ];
        let mut sim = Sim::new(lossless(seed), faults);
        let hub = sim.hub_id(0).to_string();
        let found: BTreeSet<Alarm> = alarms(&mut sim, 24).into_keys().collect();
        let expected = BTreeSet::from([Alarm::HubOffline { hub }, Alarm::SiteOffline { site: "site-2".into() }]);
        assert_eq!(found, expected, "seed {seed}");
    }
}

#[test]
fn dead_sensors_are_all_found_and_in_time() {
    for seed in 0..5 {
        let faults = vec![Fault::SensorDies { sensor: 5, at: 4 * HOUR }, Fault::BadUpdate { at: 8 * HOUR, share: 0.1 }];
        let mut sim = Sim::new(lossless(seed), faults);
        let found = alarms(&mut sim, 24);
        let dead: BTreeMap<String, u64> = sim.dead().map(|(id, t)| (id.to_string(), t)).collect();
        assert!(dead.len() > 1);
        assert_eq!(found.len(), dead.len(), "seed {seed}");
        for (sensor, died) in dead {
            let at = found[&Alarm::SensorOffline { sensor }];
            // Four intervals, and at most two beats of a hub and one minute of checking more.
            assert!(at > died && at - died <= 43 * MINUTE, "seed {seed}: {} min", (at - died) / MINUTE);
        }
    }
}

#[test]
fn sensor_that_dies_during_a_break_is_found_after_it() {
    let faults = vec![Fault::Uplink { site: 0, from: 3 * HOUR, to: 6 * HOUR }, Fault::SensorDies { sensor: 0, at: 4 * HOUR }];
    let mut sim = Sim::new(lossless(3), faults);
    let sensor = sim.sensor_id(0).to_string();
    let at = alarms(&mut sim, 12)[&Alarm::SensorOffline { sensor }];
    assert!(at > 6 * HOUR && at < 7 * HOUR);
}

#[test]
fn held_events_arrive_with_their_original_times() {
    let mut sim = Sim::new(lossless(1), vec![Fault::Uplink { site: 0, from: HOUR, to: 2 * HOUR }]);
    let late = sim.run_until(3 * HOUR).into_iter().filter(|a| match &a.event {
        fleetcraft_model::Event::Heard { t, .. } | fleetcraft_model::Event::Status { t, .. } => *t < a.at,
        _ => false,
    });
    let late: Vec<_> = late.collect();
    assert!(!late.is_empty() && late.iter().all(|a| a.at == 2 * HOUR));
}

#[test]
fn everything_is_online_after_the_breaks() {
    let mut sim = Sim::new(lossless(2), vec![Fault::Uplink { site: 0, from: HOUR, to: 5 * HOUR }]);
    let mut fleet = sim.fleet();
    for a in sim.run_until(6 * HOUR) {
        fleet.apply(&a.event, a.at).unwrap();
    }
    assert_eq!(fleet.count(Connection::Online, 6 * HOUR), 9 + 120);
}

#[test]
fn losses_in_runs_do_not_flood_with_wrong_alarms() {
    let mut wrong = 0;
    for seed in 1..=5 {
        let config = Config { hubs_per_site: 1, loss: 0.1, burst: 3.0, seed, ..Config::default() };
        wrong += alarms(&mut Sim::new(config, vec![]), 24).keys().filter(|a| matches!(a, Alarm::SensorOffline { .. })).count();
    }
    // 600 sensors for a day. Judged as if the losses were independent, more than half of them were called offline.
    assert!(wrong <= 10, "{wrong}");
}
