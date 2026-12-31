// SPDX-License-Identifier: Apache-2.0
use crate::{count::Counts, Event, Millis};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Transmissions that a hub's share of what it hears is averaged over.
const SHARE_WINDOW: u32 = 20;
/// A hub that hears at least this share of a sensor's transmissions is one of its regular hubs.
const REGULAR_SHARE: f32 = 0.5;
/// A sensor is called offline when a living one would stay unheard this long only with this probability.
const CHANCE: f32 = 1e-4;
/// No link is trusted more than this, however well it has worked.
const BEST_SHARE: f32 = 0.95;
/// A single gap teaches at most this many transmissions: a sensor that lay in a drawer for a month is not used to it.
const LONGEST_GAP: u32 = 24;
/// How many transmissions of its own a sensor needs before they weigh as much as what the rest of the fleet does.
const FLEET_WEIGHT: f32 = 10.0;
/// Hubs stamp the same transmission with their own clocks. Times this close, or a quarter of the interval if that is less, are one.
const SAME: Millis = 5000;
/// Gaps fade from memory over about this many transmissions.
const GAP_MEMORY: f32 = 2000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    /// Registered but never heard.
    Waiting,
    Online,
    Late,
    Offline,
    /// Nobody is listening, so nothing can be said.
    Unknown,
}

/// Limits as multiples of the device's own reporting interval.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Factors {
    pub late: u32,
    pub offline: u32,
}

impl Default for Factors {
    fn default() -> Self {
        Self { late: 2, offline: 4 }
    }
}

/// How one hub hears one sensor.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reception {
    /// Moving share of the sensor's transmissions that this hub heard while it was listening, 0..=1.
    pub share: f32,
    pub rssi: Option<f32>,
    pub last: Millis,
    /// Transmissions behind `share`, at most the window.
    samples: u32,
    /// The newest transmission already counted in `share`.
    counted: Millis,
}

impl Reception {
    fn step(&self) -> f32 {
        1.0 / self.samples.max(1) as f32
    }

    fn missed(&mut self, times: u32, t: Millis) {
        for _ in 0..times {
            self.samples = (self.samples + 1).min(SHARE_WINDOW);
            self.share *= 1.0 - self.step();
        }
        self.counted = t;
    }

    /// The share that can be relied on: the measured one less two standard deviations of its error.
    fn sure_share(&self) -> f32 {
        let a = self.step();
        let deviation = (self.share * (1.0 - self.share) * a / (2.0 - a)).max(0.0).sqrt();
        (self.share - 2.0 * deviation).clamp(0.0, BEST_SHARE)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Hub {
    site: String,
    interval: Millis,
    /// Arrival of the newest message through this hub.
    seen: Option<Millis>,
    /// Start of the present unbroken stretch of listening.
    since: Millis,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Sensor {
    site: String,
    interval: Millis,
    last: Option<Millis>,
    /// Transmissions heard by anyone.
    heard: u32,
    receptions: BTreeMap<String, Reception>,
    #[serde(default)]
    gaps: Gaps,
}

/// How a living sensor falls silent. Losses come in runs, so they are not independent of each other.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Gaps {
    transmissions: f32,
    /// Transmissions that no hub heard, although the best one was listening.
    missed: f32,
    /// Unbroken runs of those.
    runs: f32,
}

impl Gaps {
    fn add(&mut self, missed: u32, memory: f32) {
        let keep = 1.0 - 1.0 / memory;
        let missed = missed.min(LONGEST_GAP) as f32;
        self.transmissions = self.transmissions * keep + 1.0 + missed;
        self.missed = self.missed * keep + missed;
        self.runs = self.runs * keep + f32::from(missed > 0.0);
    }

    /// Probability that a transmission starts a gap, and that a gap goes on by one more. Weighted with `prior`.
    fn odds(&self, prior: (f32, f32), weight: f32) -> (f32, f32) {
        let starts = (self.runs + prior.0 * weight) / (self.transmissions - self.missed + self.runs + weight);
        let goes_on = (self.missed - self.runs + prior.1 * weight) / (self.missed + weight);
        (starts.min(1.0), goes_on)
    }

    /// Logarithm of the probability that a living sensor has a gap of at least `missed` transmissions. How often a gap goes on
    /// is known only from the gaps seen (a beta distribution), so little history makes long gaps more believable.
    fn chance(&self, missed: u32, prior: (f32, f32), weight: f32) -> f32 {
        let (starts, _) = self.odds(prior, weight);
        let went_on = self.missed - self.runs + prior.1 * weight;
        let all = self.missed + weight;
        let mut chance = starts.ln();
        for n in 0..missed.saturating_sub(1) {
            if chance <= CHANCE.ln() {
                break;
            }
            chance += ((went_on + n as f32) / (all + n as f32)).ln();
        }
        chance
    }
}

/// What somebody should be told. Consequences are counted, not listed as alarms of their own.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "alarm", rename_all = "snake_case")]
pub enum Alarm {
    /// Every hub of the site is silent: power or uplink of the site.
    SiteOffline { site: String },
    HubOffline { hub: String },
    SensorOffline { sensor: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownDevice(pub String);

impl std::fmt::Display for UnknownDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "device {} is not registered", self.0)
    }
}

impl std::error::Error for UnknownDevice {}

/// Can be stored and read back, so that a restart does not forget what is normal for each link.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Fleet {
    factors: Factors,
    /// Since when this server has listened. Before that the silence was its own.
    started: Millis,
    hubs: BTreeMap<String, Hub>,
    sensors: BTreeMap<String, Sensor>,
    /// Of all sensors together, for those that have little history of their own.
    #[serde(default)]
    gaps: Gaps,
    /// Not part of what is stored of the fleet: the counts are stored and cleared at the same moment.
    #[serde(skip)]
    counts: Counts,
}

impl Fleet {
    pub fn new(factors: Factors) -> Self {
        Self { factors, ..Self::default() }
    }

    /// What has been counted since `clear_counts`.
    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    pub fn clear_counts(&mut self) {
        self.counts = Counts::default();
    }

    pub fn is_hub(&self, id: &str) -> bool {
        self.hubs.contains_key(id)
    }

    /// The reporting interval of a sensor.
    pub fn sensor_interval(&self, id: &str) -> Option<Millis> {
        self.sensors.get(id).map(|s| s.interval)
    }

    /// The connection of a device as a sensor, also when it is a hub as well.
    pub fn sensor_connection(&self, id: &str, now: Millis) -> Option<Connection> {
        self.sensors.get(id).map(|s| self.sensor_state(s, now))
    }

    /// Tells that the server starts to listen now. Hubs are given time to report before they are called silent.
    pub fn start(&mut self, now: Millis) {
        self.started = now;
    }

    /// Registers a hub that reports at least every `interval`, or changes a registered one. What is known of it stays.
    pub fn add_hub(&mut self, id: &str, site: &str, interval: Millis) {
        let hub = self.hubs.entry(id.into()).or_insert(Hub { site: String::new(), interval, seen: None, since: 0 });
        hub.site = site.into();
        hub.interval = interval;
    }

    /// Registers a sensor that reports at least every `interval`, or changes a registered one. What is known of it stays.
    pub fn add_sensor(&mut self, id: &str, site: &str, interval: Millis) {
        let new = Sensor { site: String::new(), interval, last: None, heard: 0, receptions: BTreeMap::new(), gaps: Gaps::default() };
        let sensor = self.sensors.entry(id.into()).or_insert(new);
        sensor.site = site.into();
        sensor.interval = interval;
    }

    /// Forgets the hubs and the sensors that `hub` and `sensor` do not keep.
    pub fn retain(&mut self, hub: impl Fn(&str) -> bool, sensor: impl Fn(&str) -> bool) {
        self.hubs.retain(|id, _| hub(id));
        self.sensors.retain(|id, _| sensor(id));
        self.sensors.values_mut().for_each(|s| s.receptions.retain(|id, _| hub(id)));
    }

    /// When the device was last heard: for a hub the arrival of its newest message, for a sensor the time of sending.
    pub fn last_heard(&self, id: &str) -> Option<Millis> {
        self.hubs.get(id).and_then(|h| h.seen).max(self.sensors.get(id).and_then(|s| s.last))
    }

    /// Takes in one event that arrived at `now`. Events may arrive late and out of order.
    pub fn apply(&mut self, event: &Event, now: Millis) -> Result<(), UnknownDevice> {
        match event {
            Event::Heard { device, hub, t, rssi, .. } => {
                if !self.hubs.contains_key(hub) {
                    return Err(UnknownDevice(hub.clone()));
                }
                if !self.sensors.contains_key(device) {
                    return Err(UnknownDevice(device.clone()));
                }
                self.hub_alive(hub, now);
                self.sensor_heard(device, hub, *t, *rssi, now);
                Ok(())
            }
            Event::Measurement { device, .. } | Event::Status { device, .. } | Event::Reply { device, .. } => {
                if let Event::Status { t, battery_mv, charge_used_mah, .. } = event {
                    if self.hubs.contains_key(device) || self.sensors.contains_key(device) {
                        self.counts.battery(device, *t, *battery_mv, *charge_used_mah);
                    }
                }
                if self.hubs.contains_key(device) {
                    self.hub_alive(device, now);
                    Ok(())
                } else if self.sensors.contains_key(device) {
                    // Content only: that the sensor was heard comes in its own event, with the hub.
                    Ok(())
                } else {
                    Err(UnknownDevice(device.clone()))
                }
            }
        }
    }

    fn hub_alive(&mut self, hub: &str, now: Millis) {
        let late = u64::from(self.factors.late);
        if let Some(h) = self.hubs.get_mut(hub) {
            // Over a stop of the server nothing is known.
            if let Some(seen) = h.seen.filter(|seen| *seen >= self.started && *seen < now) {
                self.counts.hub(hub, seen, now, now - seen <= u64::from(self.factors.offline) * h.interval);
            }
            if h.seen.is_none_or(|seen| now.saturating_sub(seen) > late * h.interval) {
                h.since = now;
            }
            h.seen = Some(h.seen.map_or(now, |seen| seen.max(now)));
        }
    }

    fn sensor_heard(&mut self, sensor: &str, hub: &str, t: Millis, rssi: Option<f32>, now: Millis) {
        let Some(mut s) = self.sensors.remove(sensor) else { return };
        let t = s.last.filter(|last| last.abs_diff(t) <= SAME.min(s.interval / 4)).unwrap_or(t);
        if s.last.is_none_or(|last| t > last) {
            if let Some(last) = s.last {
                // The interval tells how many transmissions nobody heard. A longer gap is the sensor's own silence.
                let all_sent = ((t - last + s.interval / 2) / s.interval.max(1)).max(1);
                let sent = all_sent.min(self.factors.offline.into()) as u32;
                let best = s.receptions.iter().max_by(|a, b| a.1.share.total_cmp(&b.1.share)).and_then(|(id, _)| self.hubs.get(id));
                let listened = best.is_some_and(|h| h.since <= last && self.hub_state(h, now) == Connection::Online);
                self.counts.heard(sensor, s.last, t, all_sent - 1, s.interval, listened);
                if listened {
                    let missed = (all_sent - 1).min(LONGEST_GAP.into()) as u32;
                    s.gaps.add(missed, GAP_MEMORY);
                    self.gaps.add(missed, GAP_MEMORY * self.sensors.len().max(1) as f32);
                }
                for (id, r) in &mut s.receptions {
                    let listened = self.hubs.get(id).is_some_and(|h| h.since <= last && self.hub_state(h, now) == Connection::Online);
                    if listened {
                        r.missed(sent, t); // Turned into a hit below, and when the other hubs tell that they heard it.
                    }
                }
            }
            if s.last.is_none() {
                self.counts.heard(sensor, None, t, 0, s.interval, true);
            }
            s.last = Some(t);
            s.heard = s.heard.saturating_add(1);
        }
        // An earlier transmission that arrives late is history and does not change the present state.
        if s.last == Some(t) {
            let missed_before = (s.heard - 1).min(SHARE_WINDOW - 1);
            let r = s.receptions.entry(hub.into()).or_insert(Reception { share: 0.0, rssi: None, last: 0, samples: missed_before, counted: 0 });
            let new = r.samples == missed_before && r.last == 0 && r.share == 0.0;
            if new || r.last != t {
                if new || r.counted != t {
                    r.missed(1, t);
                }
                r.share = (r.share + r.step()).min(1.0);
                self.counts.link(sensor, hub, t, rssi);
            }
            r.last = t;
            r.rssi = rssi.or(r.rssi);
        }
        self.sensors.insert(sensor.into(), s);
    }

    fn hub_state(&self, hub: &Hub, now: Millis) -> Connection {
        let Some(seen) = hub.seen else { return Connection::Waiting };
        let age = now.saturating_sub(seen.max(self.started));
        if age < u64::from(self.factors.late) * hub.interval {
            Connection::Online
        } else if age <= u64::from(self.factors.offline) * hub.interval {
            Connection::Late
        } else {
            Connection::Offline
        }
    }

    fn sensor_state(&self, sensor: &Sensor, now: Millis) -> Connection {
        let Some(last) = sensor.last else { return Connection::Waiting };
        let mut listening = false;
        let mut all_offline = true;
        let mut longest = 0;
        // Logarithm of the probability that a living sensor would have stayed unheard for so long.
        let mut chance = 0.0;
        for (id, r) in &sensor.receptions {
            let Some(hub) = self.hubs.get(id) else { continue };
            // Time this hub has certainly listened since the sensor was last heard.
            let listened = hub.seen.unwrap_or(0).saturating_sub(last.max(hub.since));
            let share = r.sure_share();
            if share > 0.0 {
                longest = longest.max(listened);
                chance += (1.0 - share).ln() * (listened as f32 / sensor.interval.max(1) as f32);
            }
            if r.share >= REGULAR_SHARE || r.last == last {
                let state = self.hub_state(hub, now);
                listening |= state == Connection::Online;
                all_offline &= state == Connection::Offline;
            }
        }
        // The same from the gaps this sensor has had before. The more probable of the two explanations counts.
        let enough = longest > u64::from(self.factors.offline) * sensor.interval && chance <= CHANCE.ln();
        let missed = (longest / sensor.interval.max(1)).min(10_000) as u32;
        if enough && sensor.gaps.chance(missed, self.gaps.odds((0.05, 0.5), 1.0), FLEET_WEIGHT) <= CHANCE.ln() {
            Connection::Offline
        } else if all_offline {
            Connection::Unknown
        } else if now.saturating_sub(last) < u64::from(self.factors.late) * sensor.interval {
            Connection::Online
        } else if listening {
            Connection::Late
        } else {
            Connection::Unknown
        }
    }

    /// Connection of a hub or a sensor at `now`.
    pub fn connection(&self, id: &str, now: Millis) -> Option<Connection> {
        self.hubs
            .get(id)
            .map(|h| self.hub_state(h, now))
            .or_else(|| self.sensors.get(id).map(|s| self.sensor_state(s, now)))
    }

    /// The hub that hears the sensor best. Computed, never set.
    pub fn main_hub(&self, sensor: &str) -> Option<&str> {
        let s = self.sensors.get(sensor)?;
        s.receptions.iter().max_by(|a, b| rank(a.1).partial_cmp(&rank(b.1)).unwrap()).map(|(id, _)| id.as_str())
    }

    /// Every hub that has heard the sensor.
    pub fn receptions(&self, sensor: &str) -> impl Iterator<Item = (&str, &Reception)> {
        self.sensors.get(sensor).into_iter().flat_map(|s| s.receptions.iter().map(|(id, r)| (id.as_str(), r)))
    }

    /// Sensors that no other hub hears regularly: they go silent if this hub does.
    pub fn depend_on(&self, hub: &str) -> Vec<&str> {
        let only = |s: &Sensor| {
            let mut hubs = s.regular_hubs();
            hubs.next() == Some(hub) && hubs.next().is_none()
        };
        self.sensors.iter().filter(|(_, s)| only(s)).map(|(id, _)| id.as_str()).collect()
    }

    /// Hubs, then sensors, that are in this state.
    pub fn in_state(&self, state: Connection, now: Millis) -> impl Iterator<Item = &str> {
        let hubs = self.hubs.iter().filter(move |(_, h)| self.hub_state(h, now) == state).map(|(id, _)| id.as_str());
        let sensors = self.sensors.iter().filter(move |(_, s)| self.sensor_state(s, now) == state);
        hubs.chain(sensors.map(|(id, _)| id.as_str()))
    }

    /// Number of devices in each state.
    pub fn count(&self, state: Connection, now: Millis) -> usize {
        self.hubs.values().filter(|h| self.hub_state(h, now) == state).count()
            + self.sensors.values().filter(|s| self.sensor_state(s, now) == state).count()
    }

    /// Sensors of a site that nothing can be said of.
    pub fn unknown_at(&self, site: &str, now: Millis) -> usize {
        self.sensors.values().filter(|s| s.site == site && self.sensor_state(s, now) == Connection::Unknown).count()
    }

    /// Present alarms, cause first: a silent site hides its hubs, and a silent hub never makes alarms of its sensors.
    pub fn alarms(&self, now: Millis) -> Vec<Alarm> {
        let mut sites: BTreeMap<&str, Vec<(&str, Connection)>> = BTreeMap::new();
        for (id, hub) in &self.hubs {
            sites.entry(&hub.site).or_default().push((id, self.hub_state(hub, now)));
        }
        let mut alarms = Vec::new();
        for (site, hubs) in sites {
            let all_silent = hubs.iter().all(|(_, s)| *s == Connection::Offline);
            let any_online = hubs.iter().any(|(_, s)| *s == Connection::Online);
            if hubs.len() > 1 && all_silent {
                alarms.push(Alarm::SiteOffline { site: site.into() });
            } else if all_silent || any_online {
                let silent = hubs.iter().filter(|(_, s)| *s == Connection::Offline);
                alarms.extend(silent.map(|(id, _)| Alarm::HubOffline { hub: (*id).into() }));
            }
            // Otherwise no hub is online and some are only late: wait a moment to see if it is the whole site.
        }
        let silent = self.sensors.iter().filter(|(_, s)| self.sensor_state(s, now) == Connection::Offline);
        alarms.extend(silent.map(|(id, _)| Alarm::SensorOffline { sensor: id.clone() }));
        alarms
    }
}

fn rank(r: &Reception) -> (f32, f32) {
    (r.share, r.rssi.unwrap_or(f32::MIN))
}

impl Sensor {
    /// Hubs that hear the sensor regularly. If none does, the best one has to do.
    fn regular_hubs(&self) -> impl Iterator<Item = &str> {
        let best = self.receptions.values().map(|r| r.share).fold(0.0, f32::max);
        self.receptions.iter().filter(move |(_, r)| r.share >= REGULAR_SHARE.min(best)).map(|(id, _)| id.as_str())
    }
}
