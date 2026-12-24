//! Calls: the voice engine and its devices, and what the app does for and
//! about a call.

pub mod actions;
mod devices;
pub mod dm_alerts;
mod engine;
pub mod notices;
pub mod ring_keys;
pub mod saved_controls;
pub mod shortcuts;
pub(crate) mod status;

pub use devices::{ClipDevice, MessageMicrophone, Microphone, SoundDevice};
pub use engine::{EngineServers, start_client};
