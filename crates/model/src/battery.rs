// SPDX-License-Identifier: Apache-2.0
//! What is left in a battery and when it ends, from what a device tells once in a while.
//!
//! Voltage alone does not tell the charge: that takes a discharge curve. The best curve is that of the same battery in the
//! same device, so it is learned from those that have run out already. A device that counts its own charge needs no curve.
use crate::Day;
use serde::{Deserialize, Serialize};

/// Voltage in mV and the charge left in percent, rising.
pub type Curve = Vec<(f64, f64)>;

/// One lithium-ion cell at a light load (about 2 mA), as measured in three sensors down to 3.36 V.
const LI_ION: [(f64, f64); 13] = [
    (3365.0, 0.0),
    (3440.0, 4.0),
    (3540.0, 8.0),
    (3590.0, 11.0),
    (3640.0, 19.0),
    (3690.0, 28.0),
    (3765.0, 35.0),
    (3840.0, 45.0),
    (3915.0, 59.0),
    (3990.0, 68.0),
    (4065.0, 77.0),
    (4115.0, 91.0),
    (4165.0, 100.0),
];

/// A rise of the voltage by this share means a new or charged battery.
const RISE: f64 = 0.025;
/// The use is taken from as many days as it took to spend this many percent. Fewer would follow the noise.
const WINDOW: f64 = 15.0;
const FEWEST_DAYS: Day = 7;
/// A smaller fall than this cannot be told from the weather.
const FALL: f64 = 3.0;
/// How much wider the range is made than what the days themselves show: the curve is not exact either.
const WIDER: f64 = 1.33;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chemistry {
    LiIon,
    Alkaline,
    Nimh,
    /// Its voltage stays the same until the end.
    LiSocl2,
    /// Its voltage stays the same until the end.
    Lifepo4,
    #[default]
    Other,
}

impl Chemistry {
    pub fn flat(self) -> bool {
        matches!(self, Self::LiSocl2 | Self::Lifepo4)
    }
}

/// The battery of a device type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Battery {
    #[serde(default)]
    pub chemistry: Chemistry,
    /// Cells in series.
    #[serde(default = "one")]
    pub cells: u32,
    /// The voltage at which the device stops working.
    pub empty_mv: u32,
    /// What can be used of it, in the cold too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_mah: Option<f64>,
    /// The owner's own curve, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Curve>,
}

fn one() -> u32 {
    1
}

impl Battery {
    /// What is wrong with the description, if anything.
    pub fn fault(&self) -> Option<&'static str> {
        let rising = |c: &Curve| c.len() >= 2 && c.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1);
        if !(1..=1000).contains(&self.cells) || !(100..=1_000_000).contains(&self.empty_mv) {
            Some("cells is 1-1000 and empty_mv 100-1000000")
        } else if self.capacity_mah.is_some_and(|c| !(c > 0.0 && c < 1e9)) {
            Some("capacity_mah is more than 0")
        } else if self.curve.as_ref().is_some_and(|c| !rising(c) || c.iter().any(|p| !(0.0..=100.0).contains(&p.1))) {
            Some("curve is a list of [mV, percent left], at least two, rising, 0-100 percent")
        } else {
            None
        }
    }

    /// The curve to use before any battery of this type has run out: the owner's, or a general one.
    pub fn general(&self) -> Option<Curve> {
        let general = || {
            let cells = f64::from(self.cells);
            let c: Curve = LI_ION.iter().map(|p| (p.0 * cells, p.1)).collect();
            // A device that stops earlier leaves some of the charge unused.
            let unused = left(&c, self.empty_mv.into()).min(99.0);
            c.into_iter().map(|(mv, p)| (mv, ((p - unused) / (100.0 - unused) * 100.0).max(0.0))).collect()
        };
        self.curve.clone().or_else(|| (self.chemistry == Chemistry::LiIon).then(general))
    }
}

/// The charge left at a voltage, in percent.
pub fn left(curve: &[(f64, f64)], mv: f64) -> f64 {
    let i = curve.partition_point(|p| p.0 <= mv);
    match (i.checked_sub(1).map(|i| curve[i]), curve.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (mv - a.0) / (b.0 - a.0),
        (Some(a), None) => a.1,
        (None, Some(b)) => b.1,
        (None, None) => 0.0,
    }
}

fn middle(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// The days of each battery a device has had, the present one last. A charged battery counts as a new one.
/// Single days that stand apart from both neighbours are left out.
pub fn batteries(days: &[(Day, f64)]) -> Vec<Vec<(Day, f64)>> {
    let apart = |a: f64, b: f64| (a - b).abs() > RISE * a.min(b);
    let odd = |i: usize| i > 0 && i + 1 < days.len() && {
        let (a, x, b) = (days[i - 1].1, days[i].1, days[i + 1].1);
        apart(a, x) && apart(x, b) && !apart(a, b)
    };
    let days: Vec<_> = (0..days.len()).filter(|i| !odd(*i)).map(|i| days[i]).collect();
    let (mut all, mut start) = (Vec::new(), 0);
    for i in 1..days.len() {
        let before = middle(days[start.max(i.saturating_sub(3))..i].iter().map(|d| d.1).collect());
        if days[i].1 > before * (1.0 + RISE) {
            all.push(days[start..i].to_vec());
            start = i;
        }
    }
    all.extend((start < days.len()).then(|| days[start..].to_vec()));
    all
}

/// The part of a stretch that ends when the voltage reaches the end, if it does and was long enough to teach anything.
pub fn whole_run(days: &[(Day, f64)], empty_mv: u32) -> Option<&[(Day, f64)]> {
    let end = days.iter().position(|d| d.1 <= empty_mv.into())?;
    (end >= 7).then(|| &days[..=end])
}

/// The curve that batteries which ran out have shown, taking their use as even from start to end.
/// `general` tells how full they were at the start; without it they are taken as full.
pub fn learn(runs: &[Vec<(Day, f64)>], general: Option<&Curve>) -> Option<Curve> {
    let curves: Vec<Curve> = runs
        .iter()
        .filter_map(|run| {
            let (first, last) = (run.first()?, run.last()?);
            let full = general.map_or(100.0, |g| left(g, first.1));
            let part = |d: Day| 1.0 - f64::from(d - first.0) / f64::from(last.0 - first.0).max(1.0);
            let mut c: Curve = run.iter().map(|d| (d.1, full * part(d.0))).collect();
            c.sort_by(|a, b| a.0.total_cmp(&b.0));
            c.dedup_by(|a, b| a.0 == b.0);
            Some(c)
        })
        .collect();
    let low = curves.iter().map(|c| c[0].0).fold(f64::INFINITY, f64::min);
    let high = curves.iter().map(|c| c[c.len() - 1].0).fold(0.0, f64::max);
    let step = (high - low) / 30.0;
    if curves.is_empty() || step <= 0.0 {
        return None;
    }
    let mut most: f64 = 0.0;
    let point = |i: u32| {
        let mv = low + step * f64::from(i);
        // A run that began lower than this tells nothing of it.
        let seen: Vec<f64> = curves.iter().filter(|c| c[c.len() - 1].0 + step >= mv).map(|c| left(c, mv)).collect();
        most = most.max(seen.iter().sum::<f64>() / seen.len().max(1) as f64);
        (mv, most)
    };
    let mut c: Curve = (0..=30).map(point).collect();
    c[0].1 = 0.0;
    Some(c)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forecast {
    /// Percent of a full battery.
    pub left: f64,
    /// Percent in a day. Not known when the fall is too small to be told from the weather.
    pub per_day: Option<f64>,
    /// The same earlier with this battery, if both parts are long enough to compare.
    pub per_day_before: Option<f64>,
    /// Days until empty: the most likely, and the range in which it should be 4 times out of 5.
    pub likely: Option<f64>,
    pub earliest: Option<f64>,
    pub latest: Option<f64>,
}

/// The slope between pairs of days: the middle one, and those that a tenth is below and above.
fn slopes(w: &[(Day, f64)]) -> Option<(f64, f64, f64)> {
    let apart = ((w.last()?.0 - w[0].0) / 3).max(3);
    let mut s: Vec<f64> = Vec::new();
    for (i, a) in w.iter().enumerate() {
        s.extend(w[i..].iter().filter(|b| b.0 - a.0 >= apart).map(|b| (a.1 - b.1) / f64::from(b.0 - a.0)));
    }
    s.sort_by(f64::total_cmp);
    let n = s.len();
    (n > 0).then(|| (s[n / 2], s[n / 10], s[n * 9 / 10]))
}

/// What the days since the last change of the battery tell, with the charge left of each in percent. None: too few days.
pub fn forecast(days: &[(Day, f64)]) -> Option<Forecast> {
    let last = days.last()?;
    let now = middle(days[days.len().saturating_sub(3)..].iter().map(|d| d.1).collect());
    let mut i = days.len() - 1;
    while i > 0 && (days[i].1 - now < WINDOW || last.0 - days[i].0 < FEWEST_DAYS) {
        i -= 1;
    }
    let (w, length) = (&days[i..], last.0 - days[i].0);
    if length < FEWEST_DAYS || w.len() < 4 {
        return None;
    }
    let (use_, low, high) = slopes(w)?;
    if use_ * f64::from(length) < FALL {
        let least = now / (FALL.max(high * f64::from(length)) / f64::from(length));
        return Some(Forecast { left: now, per_day: None, per_day_before: None, likely: None, earliest: Some(least), latest: None });
    }
    let before = &days[..i + 1];
    let long = before.len() >= 4 && days[i].0 - days[0].0 >= 14 && before[0].1 - days[i].1 >= WINDOW;
    Some(Forecast {
        left: now,
        per_day: Some(use_),
        per_day_before: if long { slopes(before).map(|s| s.0).filter(|s| *s > 0.0) } else { None },
        likely: Some(now / use_),
        earliest: Some(now / high / WIDER),
        latest: (low > 0.0).then_some(now / low * WIDER),
    })
}
