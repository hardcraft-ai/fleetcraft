// SPDX-License-Identifier: Apache-2.0
//! A simulated fleet. The same seed always gives the same events, and the simulator knows the truth, so the model's
//! conclusions can be checked against it.

use fleetcraft_model::{Event, Factors, Fleet, Millis};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

pub const SECOND: Millis = 1000;
pub const MINUTE: Millis = 60 * SECOND;
pub const HOUR: Millis = 60 * MINUTE;

const SENSITIVITY_DBM: f64 = -110.0;
const HUB_INTERVAL: Millis = MINUTE;

#[derive(Clone, Debug)]
pub struct Config {
    pub sites: usize,
    pub hubs_per_site: usize,
    pub sensors_per_site: usize,
    pub sensor_interval: Millis,
    /// Share of transmissions lost on each link for no visible reason, 0..1.
    pub loss: f64,
    /// Mean length of a run of losses, in transmissions. At 1 each loss is independent of the others.
    pub burst: f64,
    /// Losses hit all links of a sensor at once, as when something is parked in front of it.
    pub shared: bool,
    pub seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self { sites: 3, hubs_per_site: 3, sensors_per_site: 40, sensor_interval: 10 * MINUTE, loss: 0.02, burst: 1.0, shared: false, seed: 1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The hub hears nothing and sends nothing.
    HubPower { hub: usize, from: Millis, to: Millis },
    /// The hubs of the site hear, but can send only when the uplink is back.
    Uplink { site: usize, from: Millis, to: Millis },
    SensorDies { sensor: usize, at: Millis },
    /// Every sensor gets a new version at its next message. A share of them never sends again.
    BadUpdate { at: Millis, share: f64 },
}

/// An event and the time it reached the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrival {
    pub at: Millis,
    pub event: Event,
}

struct Hub {
    id: String,
    site: usize,
    pos: (f64, f64),
}

struct Sensor {
    id: String,
    site: usize,
    pos: (f64, f64),
    died: Option<Millis>,
    updated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Action {
    Beat(usize),
    Send(usize),
}

pub struct Sim {
    config: Config,
    faults: Vec<Fault>,
    hubs: Vec<Hub>,
    sensors: Vec<Sensor>,
    queue: BinaryHeap<Reverse<(Millis, Action)>>,
    /// Events held in the hubs of a site whose uplink is down.
    held: Vec<Vec<Event>>,
    /// Links that are losing everything just now, by sensor and hub.
    bad: BTreeMap<(usize, usize), bool>,
    rng: Rng,
}

pub fn site_id(i: usize) -> String {
    format!("site-{}", i + 1)
}

impl Sim {
    pub fn new(config: Config, faults: Vec<Fault>) -> Self {
        let mut rng = Rng(config.seed);
        let mut hubs = Vec::new();
        let mut sensors = Vec::new();
        for site in 0..config.sites {
            let first = hubs.len();
            for h in 0..config.hubs_per_site {
                hubs.push(Hub { id: format!("hub-{}-{}", site + 1, h + 1), site, pos: rng.point() });
            }
            for s in 0..config.sensors_per_site {
                // An installer looks at the reception first: a place that no hub hears well is not used.
                let pos = loop {
                    let p = rng.point();
                    if hubs[first..].iter().any(|h| rssi_at(h.pos, p) > SENSITIVITY_DBM + 10.0) {
                        break p;
                    }
                };
                sensors.push(Sensor { id: format!("sensor-{}-{}", site + 1, s + 1), site, pos, died: None, updated: false });
            }
        }
        let mut queue = BinaryHeap::new();
        (0..hubs.len()).for_each(|h| queue.push(Reverse((rng.below(HUB_INTERVAL), Action::Beat(h)))));
        (0..sensors.len()).for_each(|s| queue.push(Reverse((rng.below(config.sensor_interval), Action::Send(s)))));
        let held = vec![Vec::new(); config.sites];
        Self { config, faults, hubs, sensors, queue, held, bad: BTreeMap::new(), rng }
    }

    /// A fleet with these devices registered and nothing heard yet.
    pub fn fleet(&self) -> Fleet {
        let mut fleet = Fleet::new(Factors::default());
        self.hubs.iter().for_each(|h| fleet.add_hub(&h.id, &site_id(h.site), HUB_INTERVAL));
        self.sensors.iter().for_each(|s| fleet.add_sensor(&s.id, &site_id(s.site), self.config.sensor_interval));
        fleet
    }

    pub fn hub_id(&self, i: usize) -> &str {
        &self.hubs[i].id
    }

    pub fn sensor_id(&self, i: usize) -> &str {
        &self.sensors[i].id
    }

    /// The truth: sensors that have stopped for good, and when.
    pub fn dead(&self) -> impl Iterator<Item = (&str, Millis)> {
        self.sensors.iter().filter_map(|s| s.died.map(|t| (s.id.as_str(), t)))
    }

    /// Runs to `until` and returns what reached the server, in order of arrival.
    pub fn run_until(&mut self, until: Millis) -> Vec<Arrival> {
        let mut out = Vec::new();
        while let Some(&Reverse((t, action))) = self.queue.peek() {
            if t > until {
                break;
            }
            self.queue.pop();
            self.release(t, &mut out);
            match action {
                Action::Beat(h) => {
                    self.queue.push(Reverse((t + HUB_INTERVAL, action)));
                    if self.powered(h, t) {
                        let event = status(&self.hubs[h].id, t, "1");
                        self.deliver(self.hubs[h].site, t, event, &mut out);
                    }
                }
                Action::Send(s) => self.send(s, t, &mut out),
            }
        }
        self.release(until, &mut out);
        out
    }

    fn send(&mut self, s: usize, t: Millis, out: &mut Vec<Arrival>) {
        for i in 0..self.faults.len() {
            match self.faults[i] {
                Fault::SensorDies { sensor, at } if sensor == s && t >= at => self.sensors[s].died = Some(at),
                Fault::BadUpdate { at, share } if t >= at && !self.sensors[s].updated => {
                    self.sensors[s].updated = true;
                    if self.rng.unit() < share {
                        self.sensors[s].died = Some(t);
                    }
                }
                _ => {}
            }
        }
        if self.sensors[s].died.is_some() {
            return;
        }
        // Up to 5 % early, so that the promised interval holds.
        let interval = self.config.sensor_interval;
        self.queue.push(Reverse((t + interval - self.rng.below(interval / 20 + 1), Action::Send(s))));

        let site = self.sensors[s].site;
        let mut any = false;
        let all_lost = self.config.shared && self.lost(s, 0);
        for h in 0..self.hubs.len() {
            if self.hubs[h].site != site {
                continue;
            }
            let rssi = rssi_at(self.hubs[h].pos, self.sensors[s].pos) + 3.0 * self.rng.normal();
            let lost = if self.config.shared { all_lost } else { self.lost(s, h) };
            if lost || rssi < SENSITIVITY_DBM || !self.powered(h, t) {
                continue;
            }
            any = true;
            let event = Event::Heard {
                device: self.sensors[s].id.clone(),
                hub: self.hubs[h].id.clone(),
                // Each hub has its own clock.
                t: t + 20 * h as Millis,
                rssi: Some(rssi.round() as f32),
                snr: None,
            };
            self.deliver(site, t, event, out);
        }
        if any {
            let sensor = &self.sensors[s];
            let event = status(&sensor.id, t, if sensor.updated { "2" } else { "1" });
            self.deliver(site, t, event, out);
        }
    }

    /// Whether this transmission is lost on the link. A link is good or bad and changes between them (Gilbert's model).
    fn lost(&mut self, s: usize, h: usize) -> bool {
        let Config { loss, burst, .. } = self.config;
        if burst <= 1.0 {
            return self.rng.unit() < loss;
        }
        let draw = self.rng.unit();
        let bad = self.bad.entry((s, h)).or_insert(false);
        *bad = if *bad { draw >= 1.0 / burst } else { draw < loss / (burst * (1.0 - loss)) };
        *bad
    }

    fn deliver(&mut self, site: usize, t: Millis, event: Event, out: &mut Vec<Arrival>) {
        if self.uplink_back(site, t).is_some() {
            self.held[site].push(event);
        } else {
            out.push(Arrival { at: t, event });
        }
    }

    /// Sends what was held, for uplinks that have come back by `t`.
    fn release(&mut self, t: Millis, out: &mut Vec<Arrival>) {
        for site in 0..self.held.len() {
            if self.held[site].is_empty() || self.uplink_back(site, t).is_some() {
                continue;
            }
            let ends = self.faults.iter().filter_map(|f| match f {
                Fault::Uplink { site: s, to, .. } if *s == site && *to <= t => Some(*to),
                _ => None,
            });
            let at = ends.max().unwrap_or(t);
            out.extend(self.held[site].drain(..).map(|event| Arrival { at, event }));
        }
    }

    fn powered(&self, hub: usize, t: Millis) -> bool {
        !self.faults.iter().any(|f| matches!(f, Fault::HubPower { hub: h, from, to } if *h == hub && (*from..*to).contains(&t)))
    }

    /// When the uplink of the site comes back, if it is down at `t`.
    fn uplink_back(&self, site: usize, t: Millis) -> Option<Millis> {
        self.faults.iter().find_map(|f| match f {
            Fault::Uplink { site: s, from, to } if *s == site && (*from..*to).contains(&t) => Some(*to),
            _ => None,
        })
    }
}

fn status(device: &str, t: Millis, fw: &str) -> Event {
    Event::Status { device: device.into(), t, fw: Some(fw.into()), battery_mv: None, charge_used_mah: None, uptime_s: None }
}

/// Received power without fading. An invented radio: -60 dBm at 10 m, 30 dB less for ten times the distance.
fn rssi_at(a: (f64, f64), b: (f64, f64)) -> f64 {
    let d = (a.0 - b.0).hypot(a.1 - b.1).max(1.0);
    -60.0 - 30.0 * (d / 10.0).log10()
}

/// SplitMix64. Enough for a simulation, not for keys.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: u64) -> u64 {
        (self.unit() * n as f64) as u64
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * (1.0 - self.unit()).ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }

    /// A point on a site of 600 x 600 m.
    fn point(&mut self) -> (f64, f64) {
        (self.unit() * 600.0, self.unit() * 600.0)
    }
}
