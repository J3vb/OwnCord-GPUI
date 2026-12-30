//! What the engine produces: frames for the server socket, errors and the
//! other outputs of a call.

use owncord_proto::UserId;
use std::sync::Arc;

use crate::call::{EngineState, VoiceOwner, VoiceStats};
use crate::camera::{CameraFlow, CameraProblem, CameraState};
use crate::devices::{DeviceId, DeviceReport};
use crate::rights::ShareRights;
use crate::screen::{ScreenShareProblem, ScreenShareState, ScreenSource};
use crate::security::{E2eeFailure, PeerSecurity};
use crate::sound::{SharedSound, SoundShareProblem, SoundShareState, SoundSource};

/// A frame the engine asks the client to send on the server socket.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutboundSignal {
    /// `voice_e2ee_announce` (always with `identity_public_key`,
    /// `key_slots`, `bound_offers` and `video_decode`, section 5.2).
    Announce {
        /// Ephemeral ECDH public key (base64).
        public_key: Arc<str>,
        /// Identity signature (base64, P1363).
        signature: Arc<str>,
        /// This device's identity key (base64).
        identity_public_key: Arc<str>,
        /// Decodable codecs.
        video_decode: Vec<Arc<str>>,
        /// Two key slots supported.
        key_slots: bool,
        /// v3 offers supported.
        bound_offers: bool,
    },
    /// `voice_e2ee_offer` to one peer.
    Offer {
        /// The recipient.
        target: UserId,
        /// Wrapped key (base64).
        encrypted_key: Arc<str>,
        /// GCM IV (base64).
        iv: Arc<str>,
    },
    /// `voice_speak`: this client's own ring; `None` tells the others to go
    /// back to the media server's detection.
    Speak(Option<bool>),
    /// `voice_watch`: whose screen shares and music are watched.
    Watch {
        /// Watched screen sharers.
        screens: Vec<UserId>,
        /// Music sharer listened to.
        music: Option<UserId>,
    },
}

/// Engine errors (section 6.1).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VoiceError {
    /// The room could not be joined.
    #[error("could not connect to the voice server")]
    Connect,
    /// End-to-end encryption failed.
    #[error("voice encryption failed: {0:?}")]
    E2ee(E2eeFailure),
    /// The call could not be joined: the key of whoever holds the call's is
    /// not trusted, so theirs was not taken.
    #[error("whoever holds the call's key is not trusted: {:?}", .0.trust)]
    HolderRefused(PeerSecurity),
    /// The microphone could not be sent to the call. The engine tries again;
    /// said once per run of failures.
    #[error("the microphone could not be sent to the call")]
    Microphone,
    /// The camera went off by itself; a [`CameraState::Off`] follows.
    #[error("the camera is off: {0:?}")]
    Camera(CameraProblem),
    /// The camera the user picked during a call does not work. The one
    /// before it stays, and is the one to use from now on.
    #[error("the chosen camera does not work, the one before it stays")]
    CameraKept {
        /// The one picked; `None` is the system's default, here and below.
        wanted: Option<DeviceId>,
        /// The one that stays.
        kept: Option<DeviceId>,
    },
    /// A shared sound stopped by itself; a [`SoundShareState::Off`] follows.
    #[error("the shared sound stopped: {1:?}")]
    SoundShare(SharedSound, SoundShareProblem),
    /// The shared screen stopped by itself; a [`ScreenShareState::Off`]
    /// follows.
    #[error("the shared screen stopped: {0:?}")]
    ScreenShare(ScreenShareProblem),
    /// The screen or window the user picked in place of another does not
    /// work, and the one before it is still shared.
    #[error("the chosen screen is not shared, the one before it still is")]
    ScreenShareKept {
        /// The one picked.
        picked: ScreenSource,
        /// The one that is shared.
        kept: ScreenSource,
        /// The user closed the system's dialog: nothing went wrong.
        declined: bool,
    },
    /// A newer join replaced this one.
    #[error("superseded by a newer join")]
    Superseded,
    /// The account's call is held on another device.
    #[error("the call is held on another device")]
    HeldElsewhere,
}

/// What the engine produced.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceOutputKind {
    /// A frame to send on the server socket.
    Frame(OutboundSignal),
    /// A state change.
    State(EngineState),
    /// Statistics.
    Stats(VoiceStats),
    /// An error.
    Error(VoiceError),
    /// A peer's E2EE standing changed.
    Peer(PeerSecurity),
    /// A peer that had a standing left the call. It has none until the next
    /// [`Self::Peer`], also when it is back at once.
    PeerGone(UserId),
    /// Everyone who speaks and whose sound arrives but does not decrypt, by
    /// user id; sent when it changes. The engine goes on asking for the key.
    /// Empty when the call leaves [`EngineState::Connected`].
    NotDecrypted(Arc<[UserId]>),
    /// Whose key the call waits for before it can start, once they do not
    /// answer; `None` when it no longer waits for anybody. A call starts with
    /// `None`.
    WaitsFor(Option<UserId>),
    /// Everyone who speaks in the call now, this user included, by user id;
    /// sent when it changes. A client drops it when the call leaves
    /// [`EngineState::Connected`].
    Speaking(Arc<[UserId]>),
    /// What a shared sound of this client does now, sent when it changes. A
    /// call starts with both [`SoundShareState::Off`].
    SoundShare(SharedSound, SoundShareState),
    /// What this client's shared screen does now, sent when it changes. A
    /// call starts with [`ScreenShareState::Off`].
    ScreenShare(ScreenShareState),
    /// The sounds others share in the call now, in order, played or not;
    /// sent when it changes. A call starts with none.
    SharedSounds(Arc<[SoundSource]>),
    /// A device class failed, was replaced or works again.
    Device(DeviceReport),
    /// What this client's camera does now, sent when it changes. A call
    /// starts with [`CameraState::Off`].
    Camera(CameraState),
    /// The camera's pictures stopped going out or go out again.
    CameraFlow(CameraFlow),
    /// Whether the media server takes no microphone from this user now
    /// (no permission to speak, the AFK channel, a moderator's mute). A
    /// call starts with `false`; sent when it changes.
    ListenOnly(bool),
    /// Whether this user's microphone could not be sent to the call several
    /// times in a row. The engine goes on trying. A call starts with `false`,
    /// and so does a mute or an unmute; sent when it changes.
    MicrophoneNotSent(bool),
    /// What else the media server takes from this user now. A call starts
    /// with all of it; sent when it changes.
    ShareRights(ShareRights),
}

/// One engine output, tagged with the call it belongs to.
#[derive(Debug, Clone)]
pub struct VoiceOutput {
    /// The call.
    pub owner: VoiceOwner,
    /// The output.
    pub kind: VoiceOutputKind,
}
