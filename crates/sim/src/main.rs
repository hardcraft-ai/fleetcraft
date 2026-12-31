// SPDX-License-Identifier: Apache-2.0
use fleetcraft_model::{Alarm, Connection, Millis};
use fleetcraft_sim::{site_id, Config, Fault, Sim, HOUR, MINUTE};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

const HELP: &str = "fleetcraft-sim: a simulated fleet with faults

  --sites N        sites (3)
  --hubs N         hubs per site (3)
  --sensors N      sensors per site (40)
  --interval MIN   reporting interval of a sensor (10)
  --hours N        length of the run, at least 24 with faults (24)
  --loss PERCENT   transmissions lost on each link (2)
  --burst N        mean length of a run of losses, in transmissions (1: independent)
  --shared         a loss hits all links of the sensor at once
  --seed N         same seed, same run (1)
  --no-faults      nothing breaks
  --events         print the events as JSON lines, in order of arrival, and nothing else
";

fn main() {
    if let Err(e) = run() {
        eprintln!("fleetcraft-sim: {e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::default();
    let (mut hours, mut faulty, mut events) = (24u64, true, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--sites" => config.sites = value()?.parse()?,
            "--hubs" => config.hubs_per_site = value()?.parse()?,
            "--sensors" => config.sensors_per_site = value()?.parse()?,
            "--interval" => config.sensor_interval = value()?.parse::<u64>()? * MINUTE,
            "--hours" => hours = value()?.parse()?,
            "--loss" => config.loss = value()?.parse::<f64>()? / 100.0,
            "--burst" => config.burst = value()?.parse()?,
            "--shared" => config.shared = true,
            "--seed" => config.seed = value()?.parse()?,
            "--no-faults" => faulty = false,
            "--events" => events = true,
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            _ => return Err(format!("unknown option {arg}, see --help").into()),
        }
    }
    if config.sites == 0 || config.hubs_per_site == 0 || config.sensors_per_site == 0 || config.sensor_interval == 0 {
        return Err("sites, hubs, sensors and interval must be at least 1".into());
    }
    if !(0.0..1.0).contains(&config.loss) {
        return Err("loss must be from 0 to below 100".into());
    }
    if !(config.burst >= 1.0 && config.loss / (config.burst * (1.0 - config.loss)) <= 1.0) {
        return Err("burst must be at least 1".into());
    }
    if faulty && hours < 24 {
        return Err("the faults need at least 24 hours, or use --no-faults".into());
    }
    let faults = if faulty { story(&config) } else { Vec::new() };
    let mut sim = Sim::new(config.clone(), faults.clone());
    let end = hours * HOUR;

    if events {
        let mut out = std::io::BufWriter::new(std::io::stdout().lock());
        for a in sim.run_until(end) {
            serde_json::to_writer(&mut out, &serde_json::json!({ "at": a.at, "event": a.event }))?;
            writeln!(out)?;
        }
        return Ok(());
    }

    let sensors = config.sites * config.sensors_per_site;
    println!("{} hubs, {sensors} sensors, {} sites, {hours} h, seed {}", config.sites * config.hubs_per_site, config.sites, config.seed);
    println!("\nWhat happens");
    for f in &faults {
        println!("  {}", tell(f, &sim));
    }

    println!("\nWhat FleetCraft says");
    let mut fleet = sim.fleet();
    let mut simple = Simple::new(&sim, &config);
    let mut active = BTreeSet::new();
    let (mut raised, mut received) = (0, 0);
    let mut first_alarm: BTreeMap<String, Millis> = BTreeMap::new();
    for now in (MINUTE..=end).step_by(MINUTE as usize) {
        for a in sim.run_until(now) {
            fleet.apply(&a.event, a.at)?;
            simple.apply(&a.event, a.at);
            received += 1;
        }
        simple.check(now);
        let present: BTreeSet<Alarm> = fleet.alarms(now).into_iter().collect();
        for a in present.difference(&active) {
            raised += 1;
            if let Alarm::SensorOffline { sensor } = a {
                first_alarm.entry(sensor.clone()).or_insert(now);
            }
            let silent = match a {
                Alarm::SiteOffline { site } => format!(", {} sensors unknown", fleet.unknown_at(site, now)),
                Alarm::HubOffline { hub } => format!(", {} sensors heard by no other hub", fleet.depend_on(hub).len()),
                Alarm::SensorOffline { .. } => String::new(),
            };
            println!("  {}  ALARM  {}{silent}", clock(now), name(a));
        }
        for a in active.difference(&present) {
            println!("  {}  ended  {}", clock(now), name(a));
        }
        active = present;
    }

    let dead: BTreeMap<&str, Millis> = sim.dead().collect();
    let found = dead.keys().filter(|d| first_alarm.contains_key(**d)).count();
    let wrong = first_alarm.keys().filter(|s| !dead.contains_key(s.as_str())).count();
    println!("\nAt the end");
    for state in [Connection::Online, Connection::Late, Connection::Offline, Connection::Unknown, Connection::Waiting] {
        println!("  {:<8} {}", format!("{state:?}").to_lowercase(), fleet.count(state, end));
    }
    println!("\nAgainst the truth");
    println!("  events received                      {received}");
    println!("  sensors that died                    {}, of which found {found}", dead.len());
    println!("  sensors called offline but alive     {wrong}");
    let mut delays: Vec<Millis> = dead.iter().filter_map(|(d, t)| first_alarm.get(*d).map(|a| a.saturating_sub(*t) / MINUTE)).collect();
    delays.sort_unstable();
    if let Some(longest) = delays.last() {
        println!("  minutes from death to alarm          {} (median), {longest} (longest)", delays[delays.len() / 2]);
    }
    println!("  alarms raised                        {raised}");
    println!("  alarms if each device were judged by its own silence alone: {}", simple.alarms);
    Ok(())
}

/// One of each fault, spread over a day.
fn story(c: &Config) -> Vec<Fault> {
    let site = 1 % c.sites;
    vec![
        Fault::HubPower { hub: 0, from: 3 * HOUR, to: 5 * HOUR },
        Fault::SensorDies { sensor: c.sites * c.sensors_per_site - 1, at: 6 * HOUR },
        Fault::Uplink { site, from: 9 * HOUR, to: 12 * HOUR },
        Fault::BadUpdate { at: 16 * HOUR, share: 0.05 },
    ]
}

fn tell(f: &Fault, sim: &Sim) -> String {
    match f {
        Fault::HubPower { hub, from, to } => format!("{}-{}  {} has no power", clock(*from), clock(*to), sim.hub_id(*hub)),
        Fault::Uplink { site, from, to } => {
            format!("{}-{}  {} has no uplink, its hubs keep what they hear", clock(*from), clock(*to), site_id(*site))
        }
        Fault::SensorDies { sensor, at } => format!("{}        {} dies", clock(*at), sim.sensor_id(*sensor)),
        Fault::BadUpdate { at, share } => format!("{}        an update to all sensors silences about {:.0} % of them", clock(*at), share * 100.0),
    }
}

fn name(a: &Alarm) -> String {
    match a {
        Alarm::SiteOffline { site } => format!("{site} is silent"),
        Alarm::HubOffline { hub } => format!("{hub} is offline"),
        Alarm::SensorOffline { sensor } => format!("{sensor} is offline"),
    }
}

fn clock(t: Millis) -> String {
    format!("{:02}:{:02}", t / HOUR, t % HOUR / MINUTE)
}

/// The usual way, for comparison: a device is offline when it has itself been silent for four intervals.
struct Simple {
    devices: BTreeMap<String, (Millis, Option<Millis>, bool)>,
    alarms: usize,
}

impl Simple {
    fn new(sim: &Sim, c: &Config) -> Self {
        let hubs = (0..c.sites * c.hubs_per_site).map(|i| (sim.hub_id(i).to_string(), (MINUTE, None, false)));
        let sensors = (0..c.sites * c.sensors_per_site).map(|i| (sim.sensor_id(i).to_string(), (c.sensor_interval, None, false)));
        Self { devices: hubs.chain(sensors).collect(), alarms: 0 }
    }

    fn apply(&mut self, event: &fleetcraft_model::Event, at: Millis) {
        if let fleetcraft_model::Event::Status { device, .. } = event {
            if let Some(d) = self.devices.get_mut(device) {
                d.1 = Some(at);
            }
        }
    }

    fn check(&mut self, now: Millis) {
        for (interval, seen, offline) in self.devices.values_mut() {
            let silent = seen.is_some_and(|s| now.saturating_sub(s) > 4 * *interval);
            self.alarms += usize::from(silent && !*offline);
            *offline = silent;
        }
    }
}
