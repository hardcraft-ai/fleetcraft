// SPDX-License-Identifier: Apache-2.0
use fleetcraft_model::battery::*;
use std::collections::BTreeMap;

type Run = Vec<(u32, f64)>;

fn measured() -> BTreeMap<&'static str, Run> {
    let mut runs: BTreeMap<_, Run> = BTreeMap::new();
    for line in include_str!("data/li_ion_runs.csv").lines().filter(|l| !l.starts_with('#')) {
        let v: Vec<_> = line.split(',').collect();
        runs.entry(v[0]).or_default().push((v[1].parse().unwrap(), v[2].parse().unwrap()));
    }
    runs
}

fn li_ion() -> Battery {
    serde_json::from_str(r#"{"chemistry":"li_ion","empty_mv":3365,"capacity_mah":2850}"#).unwrap()
}

/// Stands on every day of a real discharge, forecasts its end with a curve learned from the other two, and compares.
#[test]
fn end_of_real_batteries_is_forecast_from_the_others() {
    let runs = measured();
    let general = li_ion().general();
    let (mut errors, mut inside, mut asked) = (Vec::new(), 0, 0);
    for (name, run) in &runs {
        let others: Vec<Run> = runs.iter().filter(|r| r.0 != name).map(|r| r.1.clone()).collect();
        let curve = learn(&others, general.as_ref()).unwrap();
        let end = run.last().unwrap().0;
        for n in 8..run.len() {
            let days: Run = batteries(&run[..n]).pop().unwrap().iter().map(|d| (d.0, left(&curve, d.1))).collect();
            assert_eq!(days.len(), n, "no battery was changed");
            let truth = f64::from(end - days[n - 1].0);
            let Some(f) = forecast(&days) else { continue };
            let Some(likely) = f.likely else { continue };
            asked += 1;
            errors.push((likely - truth).abs());
            inside += usize::from(f.earliest.unwrap() <= truth && f.latest.is_none_or(|l| truth <= l));
            if (n - 8) % 8 == 0 {
                println!("{name}: {truth:.0} days left, forecast {likely:.0} ({:.0}-{:.0})", f.earliest.unwrap(), f.latest.unwrap_or(f64::NAN));
            }
            if let Some(before) = f.per_day_before {
                println!("{name}: {truth:.0} days left, use {:.2} of before", f.per_day.unwrap() / before);
            }
        }
    }
    errors.sort_by(f64::total_cmp);
    let median = errors[errors.len() / 2];
    println!("{asked} forecasts, median error {median:.1} days, {inside} inside the range");
    assert!(asked >= 80 && median <= 4.0);
    assert!(inside * 5 >= asked * 4 - 5);
}

#[test]
fn new_battery_begins_a_new_count_and_a_single_odd_day_does_not() {
    let mut days: Run = (0..30).map(|d| (d, 4000.0 - 10.0 * f64::from(d))).collect();
    days[12].1 = 8563.0;
    days[20].1 = 2000.0;
    assert_eq!(batteries(&days).len(), 1);
    assert_eq!(batteries(&days)[0].len(), 28);
    days.extend((30..40).map(|d| (d, 4150.0 - f64::from(d))));
    let all = batteries(&days);
    assert_eq!((all.len(), all[0].len(), all[1][0].0), (2, 28, 30));
    assert!(batteries(&[]).is_empty());
}

#[test]
fn what_cannot_be_known_is_not_claimed() {
    let even = |days: u32, per_day: f64| (0..days).map(|d| (d, 90.0 - per_day * f64::from(d))).collect::<Run>();
    assert_eq!(forecast(&even(5, 1.0)), None);
    assert_eq!(forecast(&[]), None);
    // Hardly falls: only that it lasts at least so long.
    let slow = forecast(&even(60, 0.01)).unwrap();
    assert!(slow.likely.is_none() && slow.per_day.is_none() && slow.earliest.unwrap() > 1000.0);
    let known = forecast(&even(40, 1.0)).unwrap();
    assert!((known.likely.unwrap() - 51.0).abs() < 2.0 && (known.per_day.unwrap() - 1.0).abs() < 0.01);
}

#[test]
fn doubled_use_is_seen_against_the_time_before() {
    let days: Run = (0..60).map(|d| (d, if d < 40 { 100.0 - f64::from(d) } else { 60.0 - 2.0 * f64::from(d - 40) })).collect();
    let f = forecast(&days).unwrap();
    assert!((f.per_day.unwrap() - 2.0).abs() < 0.1 && (f.per_day_before.unwrap() - 1.0).abs() < 0.3, "{f:?}");
}

#[test]
fn description_of_a_battery_is_checked() {
    assert_eq!(li_ion().fault(), None);
    let bad = |change: fn(&mut Battery)| {
        let mut b = li_ion();
        change(&mut b);
        b.fault().is_some()
    };
    assert!(bad(|b| b.cells = 0) && bad(|b| b.capacity_mah = Some(-1.0)) && bad(|b| b.curve = Some(vec![(3.0, 1.0), (2.0, 5.0)])));
    let two = Battery { cells: 2, empty_mv: 6730, ..li_ion() };
    assert!((left(&two.general().unwrap(), 7680.0) - 45.0).abs() < 0.1);
    let early = Battery { empty_mv: 3690, ..li_ion() };
    assert_eq!(left(&early.general().unwrap(), 3690.0), 0.0);
    assert_eq!(left(&early.general().unwrap(), 4165.0), 100.0);
}
