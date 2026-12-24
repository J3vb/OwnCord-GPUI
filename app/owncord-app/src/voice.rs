//! Calls: the voice engine and its devices, and what the app does for and
//! about a call.

mod devices;
pub mod dm_alerts;
mod engine;
mod identity_ask;
pub mod notices;
pub mod ring_keys;
pub mod saved_controls;
pub mod shortcuts;
pub(crate) mod status;

use owncord_client::ClientHandle;
use owncord_viewmodel::VoiceControl;

pub use devices::{ClipDevice, MessageMicrophone, Microphone, SoundDevice};
pub use engine::{EngineServers, start_client};

/// Hands the user's own mute or deafen to the client.
pub(crate) fn set_control(client: &ClientHandle, control: VoiceControl) {
    match control {
        VoiceControl::Mute(on) => client.set_voice_muted(on),
        VoiceControl::Deafen(on) => client.set_voice_deafened(on),
    }
}
