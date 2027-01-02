//! Audio and video devices: which to use, how the microphone is processed
//! and gated, what it hears and how a device class does.

use std::sync::Arc;

use crate::sound::PeerVolume;

/// An audio or video device id as the OS backend names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(pub Arc<str>);

/// Device class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    /// Microphone.
    AudioInput,
    /// Speakers or headphones.
    AudioOutput,
    /// Camera.
    Camera,
}

/// Which way a camera of a phone looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Facing {
    /// At the user.
    Front,
    /// Away from the user.
    Back,
}

/// One device the engine can use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceInfo {
    /// Backend id.
    pub id: DeviceId,
    /// Display name (sanitised before display).
    pub name: Arc<str>,
    /// Class.
    pub kind: DeviceKind,
    /// The OS default for its class.
    pub is_default: bool,
    /// Which way a camera looks, where the OS says so: on a phone.
    pub facing: Option<Facing>,
}

/// Which devices to use; `None` follows the OS default.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceSelection {
    /// Microphone.
    pub input: Option<DeviceId>,
    /// Output.
    pub output: Option<DeviceId>,
    /// Camera.
    pub camera: Option<DeviceId>,
}

/// How loud the microphone must be before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sensitivity {
    /// The engine follows the room's noise and the user's voice.
    Auto,
    /// A fixed level on the settings slider, `0..=100`: 0 lets only loud
    /// speech through, 100 sends everything (no gate).
    Manual(u8),
}

/// What happens to the user's own sound before it is sent, and how loud the
/// call plays. One set for every call; a change applies to a running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioProcessing {
    /// Take what the speakers play out of the microphone.
    pub echo_cancellation: bool,
    /// Filter out steady background noise.
    pub noise_suppression: bool,
    /// Filter out keyboards, pets and other sounds that are not a voice, on
    /// top of [`Self::noise_suppression`] (without which it does nothing).
    pub enhanced_suppression: bool,
    /// How far the sent voice runs behind the voice gate with
    /// [`Self::enhanced_suppression`], in milliseconds: the start of a short
    /// word comes along, and everything is heard that much later.
    pub voice_buffer_ms: u16,
    /// Send more soft words, and with them more coughs and other short sounds.
    /// Without [`Self::enhanced_suppression`] it counts as on.
    pub soft_speech: bool,
    /// Keep the voice at an even level.
    pub auto_gain: bool,
    /// The microphone's volume.
    pub input_volume: PeerVolume,
    /// The volume of everything the call plays, on top of each peer's own.
    pub output_volume: PeerVolume,
    /// When the microphone opens.
    pub sensitivity: Sensitivity,
}

impl Default for AudioProcessing {
    fn default() -> Self {
        Self {
            echo_cancellation: true,
            noise_suppression: true,
            enhanced_suppression: false,
            voice_buffer_ms: 100,
            soft_speech: true,
            auto_gain: true,
            input_volume: PeerVolume::DEFAULT,
            output_volume: PeerVolume::DEFAULT,
            sensitivity: Sensitivity::Auto,
        }
    }
}

/// What the open microphone hears now (the settings' level bar): after the
/// processing and the input volume, as the voice gate compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MicLevel {
    /// The loudest 10 ms since the last reading, in dBFS.
    pub level_db: f32,
    /// Where the voice gate opens, in dBFS; `None` when no gate runs.
    pub threshold_db: Option<f32>,
    /// The gate is open: this would be sent.
    pub open: bool,
}

/// What the settings do with the microphone outside a call; a call ends it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MicPreview {
    /// Nothing: the microphone is closed.
    #[default]
    Off,
    /// It is open for [`crate::VoiceEngine::mic_level`] only.
    Level,
    /// The user hears themselves as others would, on the chosen output. In a
    /// call it is no more than [`Self::Level`], also after that call.
    Hear,
}

/// Push-to-talk: whether the microphone sends
/// ([`crate::VoiceEngine::set_talk`]). It never lifts a mute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TalkGate {
    /// Not in use: the sensitivity decides.
    #[default]
    Off,
    /// The key is down: everything is sent.
    Held,
    /// The key is up: nothing is sent.
    Released {
        /// How long a microphone the key held open goes on sending, so the
        /// tail of a word is not cut.
        delay_ms: u16,
    },
}

/// How a device class does in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DeviceStatus {
    /// Works again after one of the last three.
    Working,
    /// The device in use went away or kept stopping, or the chosen one is not
    /// there or did not open; another one took over.
    Switched,
    /// The OS lists no device of this kind.
    Missing,
    /// Devices are listed, but none can be used.
    Failed,
    /// The same, because the OS keeps them away from the app.
    Refused,
}

/// A device class changed how it does, sent once per change. A call starts
/// with every device assumed to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceReport {
    /// Which class.
    pub kind: DeviceKind,
    /// How it does now.
    pub status: DeviceStatus,
}
