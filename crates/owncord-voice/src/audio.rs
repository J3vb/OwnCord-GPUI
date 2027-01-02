//! The call's audio path (section 9.5): device list, capture into the room,
//! playout of remote tracks, mute, deafen and per-peer volume.
//!
//! The engine reaches audio only through [`AudioIo`]. [`SystemAudio`] is
//! the implementation on the machine's devices (cpal, D-57); [`NoAudio`]
//! lists and opens no device and publishes nothing.
//!
//! ```text
//! capture:  device callback (mono, device rate) ─► rtrb ring ─► oc-audio-send
//!           thread ─► resampler to 48 kHz ─► framer ─► Processor (APM, RNNoise, volume, gate) ─► FrameSink (the track)
//! playout:  remote track ─► reader task (engine) ─► PeerFeed ─► rtrb ring per track
//!           ─► mixer (gain, deafen) in the output callback ─► device
//! echo:     output callback ─► rtrb ring (what was played) ─► Processor
//! ```

mod backend;
mod beside;
mod capture;
mod denoise;
mod device_name;
mod device_thread;
mod frames;
mod gate;
mod hear_self;
mod host;
mod lane;
mod lookahead;
mod loudness;
mod mixer;
mod noise_floor;
mod outside_call;
mod pace;
mod process;
mod processing;
mod reopen;
mod resample;
mod start;
mod stream_format;
mod system;
mod talk;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;

use owncord_proto::UserId;
use owncord_voice_api::{
    AudioProcessing, DeviceInfo, DeviceReport, DeviceSelection, MicLevel, MicPreview, PeerVolume,
    TalkGate,
};
use tokio::sync::mpsc;

pub use capture::{CaptureStage, FrameSink};
pub use frames::{FRAME, SAMPLE_RATE};
#[cfg(feature = "test-support")]
pub use mixer::PeerTap;
pub use mixer::{PeerFeed, PeerKey, Sound};
pub use outside_call::{
    ClipFill, ClipOutput, MAX_SOUNDS, MicProbe, RecordedFrames, Recording, RecordingState,
    SoundOutput, SoundSamples, probe_microphone,
};
pub use system::SystemAudio;

/// Capacity of the audio side's event queue to the engine.
pub(crate) const AUDIO_EVENTS: usize = 16;

/// What the audio side tells the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEvent {
    /// The voice gate's verdict on the microphone changed (`None`: no gate
    /// runs, so this client has no speaking verdict of its own).
    Ring(Option<bool>),
    /// Capture or playout failed, moved to another device because its own
    /// went away, or works again. Sent once per change within a call; a
    /// failed one is tried again as devices are listed anew, 15 s later,
    /// when the selection changes or when the next call starts. When the
    /// device thread is gone, both kinds are sent as failed.
    Device {
        /// The call it is about, as [`AudioIo::start_call`] named it.
        call: u64,
        /// What changed.
        report: DeviceReport,
    },
}

/// What the engine learned about remote media: diagnostics and tests, never
/// a decision of the audio side.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaEvent {
    /// A remote microphone or shared sound whose publication is encrypted
    /// with the call's scheme is now played.
    TrackPlayed {
        /// Its participant's user, when the identity names one.
        user: Option<UserId>,
        /// What it carries.
        sound: Sound,
    },
    /// A remote microphone or shared sound whose publication is not encrypted with
    /// the call's scheme was left unplayed and unsubscribed (E2E-5).
    TrackRefused {
        /// Its participant's user, when the identity names one.
        user: Option<UserId>,
    },
    /// A participant's frame cryptor changed state.
    E2eeState {
        /// The participant's user, when the identity names one.
        user: Option<UserId>,
        /// `false` for a decryption, encryption or key failure.
        ok: bool,
        /// The state's name.
        state: &'static str,
    },
}

/// The audio side of the engine. Calls are quick and never block on a
/// device; the engine calls them from its task.
pub trait AudioIo: fmt::Debug + Send + Sync + 'static {
    /// The devices that can be opened now (the last list; asking starts a
    /// new one, so a later call sees hot-plug changes).
    fn devices(&self) -> Vec<DeviceInfo>;
    /// The devices connected now: waits for a new list, not for ever. Off
    /// the UI thread.
    fn listed_devices(&self) -> Vec<DeviceInfo> {
        self.devices()
    }
    /// The devices to use from now on (also between calls).
    fn select(&self, devices: &DeviceSelection);
    /// How the microphone is processed and how loud the call plays, from now
    /// on (also between calls).
    fn set_processing(&self, _processing: &AudioProcessing) {}
    /// What the microphone does outside a call.
    fn preview_microphone(&self, _what: MicPreview) {}
    /// Tries the microphones that did not open once more, now.
    fn retry_microphone(&self) {}
    /// The user cannot hear themselves: no device plays
    /// ([`MicPreview::Hear`]).
    fn preview_failed(&self) -> bool {
        false
    }
    /// How often a microphone was opened so far. Nothing is sent while it is
    /// opened again.
    fn mic_opens(&self) -> u64 {
        0
    }
    /// The open microphone's level since the last call.
    fn mic_level(&self) -> Option<MicLevel> {
        None
    }
    /// Opens or closes the microphone for push-to-talk (also between calls).
    fn set_talk(&self, _gate: TalkGate) {}
    /// Mutes or unmutes the microphone: muted, no frame is sent and the
    /// capture device is closed.
    fn set_muted(&self, muted: bool);
    /// Deafens or undeafens playout.
    fn set_deafened(&self, deafened: bool);
    /// The playback volume of one kind of a peer's sound.
    fn set_volume(&self, user: UserId, sound: Sound, volume: PeerVolume);

    /// Whether a microphone track is worth publishing (a capture device
    /// path exists).
    fn captures(&self) -> bool {
        false
    }
    /// A call started: open playout; mute and deafen start off here, and
    /// the engine then mutes and deafens until the client's controls come.
    /// `call` names it in [`AudioEvent::Device`]; no two calls share one.
    fn start_call(&self, _call: u64) {}
    /// The call ended: close capture and playout, forget its volumes.
    fn end_call(&self) {}
    /// Where captured frames go from now on (`None`: nowhere). The engine
    /// attaches the published track only after its send key slot is set.
    fn attach_microphone(&self, _sink: Option<Arc<dyn FrameSink>>) {}
    /// A playout ring for a new remote track of `user` (`None`: unknown
    /// participant, played at unity). `None` when nothing plays.
    fn add_peer(&self, _user: Option<UserId>, _sound: Sound) -> Option<PeerFeed> {
        None
    }
    /// The track behind `key` ended.
    fn remove_peer(&self, _key: PeerKey) {}
    /// What the engine learned about remote media (see [`MediaEvent`]).
    /// Quick; never waits.
    fn media_event(&self, _event: MediaEvent) {}
    /// The event queue to the engine; the first call takes it.
    fn take_events(&self) -> Option<mpsc::Receiver<AudioEvent>> {
        None
    }
}

/// No audio devices: nothing is captured or played.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoAudio;

impl AudioIo for NoAudio {
    fn devices(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }

    fn select(&self, _devices: &DeviceSelection) {}

    fn set_muted(&self, _muted: bool) {}

    fn set_deafened(&self, _deafened: bool) {}

    fn set_volume(&self, _user: UserId, _sound: Sound, _volume: PeerVolume) {}
}

#[cfg(test)]
pub(crate) use mixer::{MixerControl, SharedMixer, mixer as new_mixer};
