//! The call's audio path (section 9.5): device list, capture into the room,
//! playout of remote tracks, mute, deafen and per-peer volume.
//!
//! The engine reaches audio only through [`AudioIo`]. [`NoAudio`] is the
//! implementation this build ships: it lists and opens no device and
//! publishes nothing, so a call carries no microphone track.

use std::fmt;

use owncord_proto::UserId;
use owncord_voice_api::{DeviceInfo, DeviceSelection, PeerVolume};

/// The audio side of the engine. Calls are quick and never block on a
/// device; the engine calls them from its task.
pub trait AudioIo: fmt::Debug + Send + Sync + 'static {
    /// The devices that can be opened now.
    fn devices(&self) -> Vec<DeviceInfo>;
    /// The devices to use from now on (also between calls).
    fn select(&self, devices: &DeviceSelection);
    /// Mutes or unmutes the microphone.
    fn set_muted(&self, muted: bool);
    /// Deafens or undeafens playout.
    fn set_deafened(&self, deafened: bool);
    /// One peer's playback volume.
    fn set_volume(&self, user: UserId, volume: PeerVolume);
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

    fn set_volume(&self, _user: UserId, _volume: PeerVolume) {}
}
