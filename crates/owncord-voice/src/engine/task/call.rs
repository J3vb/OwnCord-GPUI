//! What one call holds: its room and media state, its keys and switches, and
//! what a finished background future brings back.

use owncord_crypto::KeySlot;
use owncord_proto::{ChannelId, SessionId};
use owncord_voice_api::{
    DeviceKind, DeviceReport, DeviceStatus, ShareRights, SharedSound, VideoSource, VoiceOwner,
    VoiceToken,
};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::super::own_speaking::RingAnnouncer;
use super::super::speakers::Speakers;
use super::super::video::{LiveVideo, Own};
use super::camera::CallCamera;
use super::heard_sounds::CallSounds;
use super::publish_video::{CallVideo, RoomVideos};
use super::share_screen::CallScreen;
use super::share_sound::{CallShares, RoomShares};
use super::{LiveAudio, LiveStats};
use crate::e2ee::{E2eeMachine, FrameKey};
use crate::room::{
    BoxFuture, JoinFailed, LocalMic, LocalSound, LocalVideo, MediaRoom, PublishFailed, Rights,
    RoomCounters, RoomSignal, SlotKey, StreamCounters, VideoSpec, WantedSounds, WantedVideo,
};

pub(super) enum Media {
    /// No room: no key yet, or waiting for older rooms to close.
    Idle,
    /// A retry is due at this instant.
    Backoff(Instant),
    /// Join `id` is running; `cancel` ends it.
    Joining { id: u64, cancel: CancellationToken },
    /// In room `id` since `since`.
    Live {
        id: u64,
        room: LiveRoom,
        events: mpsc::Receiver<RoomSignal>,
        since: Instant,
        audio: LiveAudio,
        /// This client's own camera and screen.
        own: Box<RoomVideos>,
        shares: Box<RoomShares>,
        video: Box<LiveVideo>,
        stats: Box<LiveStats>,
        /// The SDK is restoring the connection, until this time at most.
        restoring: Option<Instant>,
    },
}

/// A joined room, from the moment its join returns until its close has
/// finished. One dropped with the room still inside (the task unwound, or a
/// close in flight was dropped with the task set) starts the room's close
/// on the runtime, so the media server never keeps a session this client
/// no longer drives.
pub(in crate::engine) struct LiveRoom(pub(super) Option<Box<dyn MediaRoom>>);

impl LiveRoom {
    pub(super) fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        self.0.as_ref().is_some_and(|r| r.set_key(slot, material))
    }

    pub(super) fn send_with(&self, slot: KeySlot) {
        if let Some(r) = &self.0 {
            r.send_with(slot);
        }
    }

    pub(super) fn hold(&self, hold: bool) {
        if let Some(r) = &self.0 {
            r.hold(hold);
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> Option<BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_microphone(bitrate))
    }

    pub(super) fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> Option<BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_video(spec))
    }

    pub(super) fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> Option<BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_sound(sound))
    }

    pub(in crate::engine) fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        self.0
            .as_ref()
            .map_or_else(Vec::new, |r| r.receive_video(wanted))
    }

    pub(super) fn repair_video(&self, on: bool) {
        if let Some(r) = &self.0 {
            r.repair_video(on);
        }
    }

    pub(super) fn receive_sounds(&self, wanted: WantedSounds) {
        if let Some(r) = &self.0 {
            r.receive_sounds(wanted);
        }
    }

    pub(super) fn counters(&self) -> Option<BoxFuture<Option<RoomCounters>>> {
        self.0.as_ref().map(|r| r.counters())
    }

    pub(super) fn video_counters(
        &self,
        source: VideoSource,
    ) -> Option<BoxFuture<Option<StreamCounters>>> {
        self.0.as_ref().map(|r| r.video_counters(source))
    }

    /// Closes the room; the room stays inside until the close has finished.
    pub(super) async fn close(mut self) {
        if let Some(room) = &self.0 {
            room.close().await;
        }
        self.0 = None;
    }
}

impl Drop for LiveRoom {
    fn drop(&mut self) {
        if let Some(room) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            // detached: ends once the room said goodbye; without it the server times the
            // user out.
            drop(runtime.spawn(room.close()));
            drop(room);
        }
    }
}

pub(super) struct Call {
    pub(super) owner: VoiceOwner,
    pub(super) url: url::Url,
    pub(super) token: VoiceToken,
    pub(super) machine: E2eeMachine,
    pub(super) keys: [Option<FrameKey>; 2],
    pub(super) send: KeySlot,
    pub(super) secured: bool,
    pub(super) media: Media,
    /// Joins that failed in a row.
    pub(super) failures: u32,
    /// A room was joined once in this call, or in the lost one it goes on
    /// for: retries are reconnects.
    pub(super) was_live: bool,
    /// When the call lost its room; kept over rooms that did not last.
    pub(super) lost_at: Option<Instant>,
    /// The media server takes no microphone from this user now.
    pub(super) listen_only: bool,
    /// What else it takes.
    pub(super) rights: ShareRights,
    pub(super) video: CallVideo,
    pub(super) camera: CallCamera,
    pub(super) screen: CallScreen,
    pub(super) sounds: CallSounds,
    pub(super) shares: CallShares,
    /// What the server wants the microphone sent with, in bit/s.
    pub(super) mic_bitrate: Option<u32>,
    /// Self-muted; true from the call's start until a `SetMuted` for it.
    pub(super) muted: bool,
    /// Self-deafened (also mutes the microphone, as the current client);
    /// true from the call's start until a `SetDeafened` for it.
    pub(super) deafened: bool,
    /// The voice gate's verdict (`None`: no gate runs).
    pub(super) verdict: Option<bool>,
    pub(super) ring: RingAnnouncer,
    /// Who speaks in the call.
    pub(super) speakers: Speakers,
    /// Failed microphone publishes in a row in the current room, since the
    /// last unmute.
    pub(super) publish_tries: u32,
    /// The client was told that the microphone cannot be sent for now.
    pub(super) mic_not_sent: bool,
    /// Device classes last reported missing or failed.
    pub(super) devices_down: Vec<DeviceKind>,
}

impl Call {
    /// Whether `report` says something new: a class already down is not
    /// reported down again.
    pub(super) fn device_news(&mut self, report: DeviceReport) -> bool {
        let known = self.devices_down.contains(&report.kind);
        let down = !matches!(
            report.status,
            DeviceStatus::Working | DeviceStatus::Switched
        );
        match (known, down) {
            (false, true) => self.devices_down.push(report.kind),
            (true, false) => self.devices_down.retain(|k| *k != report.kind),
            _ => {}
        }
        !(known && down)
    }

    pub(super) fn key_mut(&mut self, slot: KeySlot) -> &mut Option<FrameKey> {
        let [zero, one] = &mut self.keys;
        match slot {
            KeySlot::Zero => zero,
            KeySlot::One => one,
        }
    }

    /// The microphone sends nothing: muted or deafened.
    pub(super) fn mic_muted(&self) -> bool {
        self.muted || self.deafened
    }

    /// This client's speaking ring now.
    pub(super) fn ring_state(&self) -> Option<bool> {
        self.verdict
            .map(|v| v && self.secured && !self.mic_muted() && !self.listen_only)
    }

    pub(super) fn slot_keys(&self) -> Vec<SlotKey> {
        [KeySlot::Zero, KeySlot::One]
            .into_iter()
            .zip(&self.keys)
            .filter_map(|(slot, key)| {
                key.as_ref().map(|k| SlotKey {
                    slot,
                    material: Zeroizing::new(k.expose().to_vec()),
                })
            })
            .collect()
    }
}

/// What a join made.
pub(super) struct Live {
    pub(super) room: LiveRoom,
    pub(super) events: mpsc::Receiver<RoomSignal>,
    pub(super) rights: Rights,
}

/// A finished background future.
pub(super) enum Done {
    Joined {
        id: u64,
        place: Place,
        result: Result<Live, JoinFailed>,
    },
    /// The microphone publish of room `id` ended.
    Published {
        id: u64,
        result: Result<Box<dyn LocalMic>, PublishFailed>,
    },
    /// The microphone's publication in room `id` ended.
    Withdrawn {
        id: u64,
    },
    /// The publish of this client's camera or screen in room `id` ended.
    VideoPublished {
        id: u64,
        which: Own,
        result: Result<Box<dyn LocalVideo>, PublishFailed>,
    },
    /// The publication of one in room `id` ended.
    VideoWithdrawn {
        id: u64,
        which: Own,
    },
    /// The publish of a shared sound in room `id` ended.
    SharePublished {
        id: u64,
        sound: SharedSound,
        result: Result<Box<dyn LocalSound>, PublishFailed>,
    },
    /// The publication of a shared sound in room `id` ended.
    ShareWithdrawn {
        id: u64,
        sound: SharedSound,
    },
    /// A reading of room `id`'s counters ended.
    Counted {
        id: u64,
        counters: Option<Box<RoomCounters>>,
        /// How this client's camera goes, when it is sent.
        camera: Option<StreamCounters>,
    },
    /// A reading of a camera or screen in room `id` ended.
    StreamRead {
        id: u64,
        source: VideoSource,
        counters: Option<StreamCounters>,
    },
    Closed(Place),
}

/// The media server has one room for each channel.
pub(super) type Place = (SessionId, ChannelId);

pub(super) fn place(owner: &VoiceOwner) -> Place {
    (owner.session_id, owner.channel)
}
