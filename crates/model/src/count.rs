// SPDX-License-Identifier: Apache-2.0
//! What is counted for each day (UTC), for the metrics.
use crate::Millis;
use std::collections::BTreeMap;

pub const DAY: Millis = 86_400_000;

/// Days since 1970.
pub type Day = u32;

/// The transmissions of a sensor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SensorDay {
    pub heard: u32,
    /// Heard by nobody, although the best hub was listening.
    pub lost: u32,
    /// Sent, if at all, when the best hub was not listening. Says nothing about the sensor.
    pub blind: u32,
    /// Unbroken runs of lost ones, on the day they ended, and the longest of them.
    pub gaps: u32,
    pub longest: u32,
}

/// What one hub heard of one sensor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinkDay {
    pub heard: u32,
    pub rssi_sum: f64,
    pub rssi_count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HubDay {
    pub up_ms: Millis,
    pub down_ms: Millis,
    /// Silences long enough for an alarm, on the day they ended.
    pub breaks: u32,
}

/// Counts since they were last cleared. Whoever stores them clears them.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub sensors: BTreeMap<(String, Day), SensorDay>,
    /// By sensor, hub and day.
    pub links: BTreeMap<(String, String, Day), LinkDay>,
    pub hubs: BTreeMap<(String, Day), HubDay>,
}

pub(crate) fn day(t: Millis) -> Day {
    (t / DAY) as Day
}

/// The part of each day that lies between the times.
fn days(from: Millis, to: Millis) -> impl Iterator<Item = (Day, Millis, Millis)> {
    (from / DAY..=to / DAY).map(move |d| (d as Day, from.max(d * DAY), to.min((d + 1) * DAY)))
}

impl Counts {
    /// A transmission heard at `t`, and `missing` ones since the one at `last`, each `interval` after the one before.
    pub(crate) fn heard(&mut self, sensor: &str, last: Option<Millis>, t: Millis, missing: u64, interval: Millis, listened: bool) {
        if let Some(last) = last.filter(|_| missing > 0) {
            // Spread evenly, so that a long gap falls on the days it covers. The last day gets what rounding left.
            let mut left = missing;
            for (d, from, to) in days(last, t) {
                let part = if d == day(t) { left } else { ((to - from) / interval.max(1)).min(left) };
                left -= part;
                let c = self.sensors.entry((sensor.into(), d)).or_default();
                *(if listened { &mut c.lost } else { &mut c.blind }) += part.min(u32::MAX.into()) as u32;
            }
        }
        let c = self.sensors.entry((sensor.into(), day(t))).or_default();
        c.heard += 1;
        if listened && missing > 0 {
            c.gaps += 1;
            c.longest = c.longest.max(missing.min(u32::MAX.into()) as u32);
        }
    }

    pub(crate) fn link(&mut self, sensor: &str, hub: &str, t: Millis, rssi: Option<f32>) {
        let c = self.links.entry((sensor.into(), hub.into(), day(t))).or_default();
        c.heard += 1;
        if let Some(rssi) = rssi {
            c.rssi_sum += f64::from(rssi);
            c.rssi_count += 1;
        }
    }

    pub(crate) fn hub(&mut self, hub: &str, from: Millis, to: Millis, up: bool) {
        for (d, from, to) in days(from, to) {
            let c = self.hubs.entry((hub.into(), d)).or_default();
            *(if up { &mut c.up_ms } else { &mut c.down_ms }) += to - from;
        }
        if !up {
            self.hubs.entry((hub.into(), day(to))).or_default().breaks += 1;
        }
    }
}
