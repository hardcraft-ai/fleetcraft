// SPDX-License-Identifier: Apache-2.0
//! The FleetCraft model: events of a fleet in, connection states and alarms out.
//!
//! The rule everything rests on: **silence proves something only if somebody was listening.** A sensor is offline when a
//! hub that normally hears it has listened long enough without hearing it. If nobody listened, the sensor is unknown.

pub mod battery;
mod count;
mod event;
mod fleet;

pub use count::{BatteryDay, Counts, Day, HubDay, LinkDay, SensorDay, DAY};
pub use event::{Event, Millis};
pub use fleet::{Alarm, Connection, Factors, Fleet, Reception, UnknownDevice};
