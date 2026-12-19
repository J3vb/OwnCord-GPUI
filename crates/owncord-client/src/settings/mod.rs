//! Settings (section 10.6): the [`registry`] declares every setting once;
//! the [`SettingsStore`] holds the values, checks changes against the
//! registry and hands saved values to a sink (`settings.json` through
//! `Persistence::attach_settings`).

pub mod registry;
mod store;

pub use registry::{SettingDef, SettingGroup, SettingKind, SettingScope, SettingValue};
pub use store::{GroupValues, NetworkSettings, SettingError, SettingsSink, SettingsStore};
