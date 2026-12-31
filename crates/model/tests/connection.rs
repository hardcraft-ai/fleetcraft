// SPDX-License-Identifier: Apache-2.0
use fleetcraft_model::{SensorDay, Alarm, Connection::*, Event, Factors, Fleet, Millis};

const S: Millis = 1000;
const MIN: Millis = 60 * S;

fn heard(device: &str, hub: &str, t: Millis) -> Event {
    Event::Heard { device: device.into(), hub: hub.into(), t, rssi: Some(-80.0), snr: None }
}

fn beat(hub: &str, t: Millis) -> Event {
    Event::Status { device: hub.into(), t, fw: None, battery_mv: None, charge_used_mah: None, uptime_s: None }
}

/// One site, hubs that beat every minute, sensors that report every ten.
fn fleet(hubs: &[&str], sensors: &[&str]) -> Fleet {
    let mut f = Fleet::new(Factors::default());
    hubs.iter().for_each(|h| f.add_hub(h, "site", MIN));
    sensors.iter().for_each(|s| f.add_sensor(s, "site", 10 * MIN));
    f
}

/// Hubs beat every minute from `from` to `to`.
fn beats(f: &mut Fleet, hubs: &[&str], from: Millis, to: Millis) {
    for m in from..=to {
        hubs.iter().for_each(|h| f.apply(&beat(h, m * MIN), m * MIN).unwrap());
    }
}

/// A day of transmissions every ten minutes from minute 0, except those that `lost` picks by number. Ends at minute 1440.
fn day(f: &mut Fleet, sensor: &str, lost: impl Fn(u64) -> bool) {
    for m in 0..=1440 {
        f.apply(&beat("h", m * MIN), m * MIN).unwrap();
        if m % 10 == 0 && !lost(m / 10) {
            f.apply(&heard(sensor, "h", m * MIN), m * MIN).unwrap();
        }
    }
}

/// Minutes of silence before the sensor is called offline.
fn patience(f: &mut Fleet, sensor: &str) -> u64 {
    (1..2000)
        .find(|m| {
            f.apply(&beat("h", (1440 + m) * MIN), (1440 + m) * MIN).unwrap();
            f.connection(sensor, (1440 + m) * MIN) == Some(Offline)
        })
        .unwrap()
}

#[test]
fn sensor_that_often_falls_silent_is_given_more_time() {
    let mut steady = fleet(&["h"], &["s"]);
    day(&mut steady, "s", |_| false);
    let mut patchy = fleet(&["h"], &["s"]);
    day(&mut patchy, "s", |n| n % 24 > 18);
    let (steady, patchy) = (patience(&mut steady, "s"), patience(&mut patchy, "s"));
    assert!((41..=90).contains(&steady), "{steady} min");
    assert!((120..=600).contains(&patchy), "{patchy} min");
}

#[test]
fn new_sensor_is_judged_by_what_is_usual_in_the_fleet() {
    let alone = {
        let mut f = fleet(&["h"], &["new"]);
        day(&mut f, "new", |n| n < 144);
        patience(&mut f, "new")
    };
    let mut f = fleet(&["h"], &["new", "s"]);
    // The old one loses a transmission now and then, but never two in a row.
    day(&mut f, "s", |n| n % 10 == 5);
    f.apply(&heard("new", "h", 1440 * MIN), 1440 * MIN).unwrap();
    let among_others = patience(&mut f, "new");
    assert!(among_others < alone, "{among_others} min, alone {alone} min");
}

#[test]
fn never_heard_is_waiting() {
    let f = fleet(&["h"], &["s"]);
    assert_eq!(f.connection("h", MIN), Some(Waiting));
    assert_eq!(f.connection("s", MIN), Some(Waiting));
    assert_eq!(f.connection("nobody", MIN), None);
    assert!(f.alarms(MIN).is_empty());
}

#[test]
fn silent_sensor_goes_late_then_offline_when_its_hub_listens() {
    let mut f = fleet(&["h"], &["s"]);
    day(&mut f, "s", |_| false);
    beats(&mut f, &["h"], 1441, 1459);
    assert_eq!(f.connection("s", 1459 * MIN), Some(Online));
    beats(&mut f, &["h"], 1460, 1480);
    assert_eq!(f.connection("s", 1480 * MIN), Some(Late));
    beats(&mut f, &["h"], 1481, 1530);
    assert_eq!(f.connection("s", 1530 * MIN), Some(Offline));
    assert_eq!(f.alarms(1530 * MIN), [Alarm::SensorOffline { sensor: "s".into() }]);
}

#[test]
fn dead_hub_is_one_alarm_and_its_sensors_are_unknown() {
    let sensors: Vec<String> = (0..40).map(|i| format!("s{i}")).collect();
    let names: Vec<&str> = sensors.iter().map(String::as_str).collect();
    let mut f = fleet(&["h"], &names);
    names.iter().for_each(|s| f.apply(&heard(s, "h", 0), 0).unwrap());
    beats(&mut f, &["h"], 0, 5);
    for m in 10..600 {
        assert_eq!(f.alarms(m * MIN), [Alarm::HubOffline { hub: "h".into() }], "minute {m}");
        assert_eq!(f.unknown_at("site", m * MIN), 40);
    }
}

#[test]
fn fast_sensor_does_not_go_offline_before_its_hub_does() {
    let mut f = Fleet::new(Factors::default());
    f.add_hub("h", "site", MIN);
    f.add_sensor("s", "site", 5 * S);
    beats(&mut f, &["h"], 0, 0);
    f.apply(&heard("s", "h", 0), 0).unwrap();
    for s in 0..600 {
        assert_ne!(f.connection("s", s * S), Some(Offline), "second {s}");
    }
    assert_eq!(f.connection("s", 600 * S), Some(Unknown));
}

#[test]
fn hub_that_returns_must_listen_before_a_sensor_is_blamed() {
    let mut f = fleet(&["h"], &["s"]);
    day(&mut f, "s", |_| false);
    beats(&mut f, &["h"], 2000, 2040);
    assert_eq!(f.connection("s", 2040 * MIN), Some(Late));
    beats(&mut f, &["h"], 2041, 2090);
    assert_eq!(f.connection("s", 2090 * MIN), Some(Offline));
}

#[test]
fn another_hub_keeps_the_sensor_known() {
    let mut f = fleet(&["a", "b"], &["s"]);
    f.apply(&heard("s", "a", 0), 0).unwrap();
    f.apply(&heard("s", "b", 0), 0).unwrap();
    beats(&mut f, &["a", "b"], 0, 1);
    beats(&mut f, &["b"], 2, 15);
    assert_eq!(f.connection("s", 15 * MIN), Some(Online));
    assert_eq!(f.alarms(15 * MIN), [Alarm::HubOffline { hub: "a".into() }]);
    assert!(f.depend_on("a").is_empty());
}

#[test]
fn hub_that_heard_the_sensor_once_proves_nothing() {
    let mut f = fleet(&["near", "far"], &["s"]);
    for i in 0..20 {
        let t = i * 10 * MIN;
        beats(&mut f, &["near", "far"], i * 10, i * 10 + 9);
        f.apply(&heard("s", "near", t), t).unwrap();
        if i == 10 {
            f.apply(&heard("s", "far", t), t).unwrap();
        }
    }
    assert_eq!(f.main_hub("s"), Some("near"));
    assert_eq!(f.depend_on("near"), ["s"]);
    beats(&mut f, &["far"], 200, 400);
    assert_eq!(f.connection("s", 400 * MIN), Some(Unknown));
    assert_eq!(f.alarms(400 * MIN), [Alarm::HubOffline { hub: "near".into() }]);
}

#[test]
fn whole_site_is_one_alarm_even_when_hubs_fall_silent_at_different_moments() {
    let mut f = fleet(&["a", "b"], &["s"]);
    f.apply(&heard("s", "a", 0), 0).unwrap();
    beats(&mut f, &["a", "b"], 0, 9);
    f.apply(&beat("b", 9 * MIN + 50 * S), 9 * MIN + 50 * S).unwrap();
    for s in (10 * 60)..(60 * 60) {
        for alarm in f.alarms(s * S) {
            assert_eq!(alarm, Alarm::SiteOffline { site: "site".into() }, "second {s}");
        }
    }
    assert_eq!(f.alarms(3600 * S).len(), 1);
}

#[test]
fn late_and_repeated_events_do_not_turn_time_back() {
    let mut f = fleet(&["h"], &["s"]);
    beats(&mut f, &["h"], 0, 100);
    f.apply(&heard("s", "h", 100 * MIN), 100 * MIN).unwrap();
    f.apply(&heard("s", "h", 50 * MIN), 100 * MIN).unwrap();
    f.apply(&heard("s", "h", 100 * MIN), 100 * MIN).unwrap();
    assert_eq!(f.connection("s", 101 * MIN), Some(Online));
    let share = f.receptions("s").next().unwrap().1.share;
    assert!((share - 1.0).abs() < 1e-6);
}

#[test]
fn unregistered_devices_are_refused() {
    let mut f = fleet(&["h"], &["s"]);
    assert!(f.apply(&heard("x", "h", 0), 0).is_err());
    assert!(f.apply(&heard("s", "x", 0), 0).is_err());
    assert!(f.apply(&beat("x", 0), 0).is_err());
}

#[test]
fn restart_of_the_server_blames_nobody_and_forgets_nothing() {
    let mut f = fleet(&["a", "b"], &["s"]);
    beats(&mut f, &["a", "b"], 0, 60);
    (0..=6).for_each(|i| f.apply(&heard("s", "a", i * 10 * MIN), 60 * MIN).unwrap());
    let mut f: Fleet = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
    f.start(500 * MIN);
    assert!(f.alarms(501 * MIN).is_empty());
    assert_eq!(f.main_hub("s"), Some("a"));
    assert_eq!(f.alarms(505 * MIN), [Alarm::SiteOffline { site: "site".into() }]);
    beats(&mut f, &["a", "b"], 505, 540);
    assert_eq!(f.connection("s", 540 * MIN), Some(Late));
}

#[test]
fn registering_again_keeps_what_is_known() {
    let mut f = fleet(&["h"], &["s"]);
    f.apply(&heard("s", "h", MIN), MIN).unwrap();
    f.add_sensor("s", "other", 5 * MIN);
    f.add_hub("h", "other", MIN);
    assert_eq!(f.last_heard("s"), Some(MIN));
    f.retain(|_| false, |_| true);
    assert_eq!(f.connection("h", MIN), None);
}

#[test]
fn every_transmission_is_heard_lost_or_blind() {
    let mut f = fleet(&["h"], &["s"]);
    // A day and a bit from an hour before midnight. Three are lost in a row, then the hub is away for two hours.
    let start = 24 * 60 - 60;
    for m in start..start + 600 {
        if (m - start) / 60 != 5 && (m - start) / 60 != 6 {
            f.apply(&beat("h", m * MIN), m * MIN).unwrap();
            let n = (m - start) / 10;
            if m % 10 == 0 && !(10..13).contains(&n) {
                f.apply(&heard("s", "h", m * MIN), m * MIN).unwrap();
            }
        }
    }
    let days: Vec<_> = f.counts().sensors.iter().map(|((_, d), c)| (*d, *c)).collect();
    assert_eq!(days[0], (0, SensorDay { heard: 6, ..Default::default() }));
    assert_eq!(days[1], (1, SensorDay { heard: 60 - 6 - 3 - 12, lost: 3, blind: 12, gaps: 1, longest: 3 }));
    let hub: Vec<_> = f.counts().hubs.values().copied().collect();
    assert_eq!(hub[0].up_ms, 60 * MIN);
    assert_eq!((hub[1].down_ms, hub[1].breaks), (121 * MIN, 1));
    assert_eq!(f.counts().links.values().map(|l| l.heard).sum::<u32>(), 45);
}

#[test]
fn long_gap_falls_on_the_days_it_covers() {
    let mut f = fleet(&["h"], &["s"]);
    f.apply(&heard("s", "h", 0), 0).unwrap();
    beats(&mut f, &["h"], 0, 3 * 1440);
    f.apply(&heard("s", "h", 3 * 1440 * MIN), 3 * 1440 * MIN).unwrap();
    let lost: Vec<u32> = f.counts().sensors.values().map(|c| c.lost).collect();
    assert_eq!(lost.iter().sum::<u32>(), 431);
    assert!(lost[..3].iter().all(|n| (143..=144).contains(n)), "{lost:?}");
}

#[test]
fn hubs_with_slightly_different_clocks_hear_one_transmission() {
    let mut f = fleet(&["a", "b"], &["s"]);
    for n in 0..100 {
        let t = 10 * MIN * n + S;
        beats(&mut f, &["a", "b"], 10 * n, 10 * n + 9);
        f.apply(&heard("s", "a", t), t).unwrap();
        // The clock of b runs behind on every other one, so that its time is before that of a.
        let t = if n % 2 == 0 { t + 180 } else { t - 180 };
        f.apply(&heard("s", "b", t), t).unwrap();
    }
    assert_eq!(f.counts().sensors.values().map(|c| c.heard).sum::<u32>(), 100);
    assert!(f.receptions("s").all(|(_, r)| r.share > 0.99));
}
