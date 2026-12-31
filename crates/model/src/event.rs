// SPDX-License-Identifier: Apache-2.0
use serde::{Deserialize, Serialize};

/// Milliseconds since the Unix epoch, or since the start of a simulation.
pub type Millis = u64;

/// What an adapter tells the core. `t` is the time of the event at its origin, which can be long before it arrives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// This hub heard this device.
    Heard {
        device: String,
        hub: String,
        t: Millis,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rssi: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        snr: Option<f32>,
    },
    Measurement { device: String, t: Millis, quantity: String, value: f64, unit: String },
    Status {
        device: String,
        t: Millis,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fw: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        battery_mv: Option<u32>,
        /// Charge used of this battery, by the device's own count. Starts from zero when the battery is changed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        charge_used_mah: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uptime_s: Option<u64>,
    },
    Reply {
        device: String,
        t: Millis,
        command: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}
