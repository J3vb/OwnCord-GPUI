//! `owncord-voice-api` (L1).
//!
//! Owns: The `VoiceEngine` trait and its value types: `VoiceDirective`,
//! `VoiceInbound`, `VoiceOutput`, `VoiceOwner`, `CallOwnership`, device and
//! stats types; the views that carry pictures to the screen; a `FakeVoiceEngine` behind a `test-support` feature.
//!
//! Never: No implementation of the engine.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Design: section
//! 9.2 (call ownership and routing), section 3.3 (queues), D-13.
//!
//! This is a frozen interface (section 14, step 1): a change is a small
//! separate PR reviewed for architecture. Enums that will grow with the voice
//! lane are `#[non_exhaustive]`, so adding a variant does not break callers.
//!
//! Data flow (section 9.2):
//!
//! ```text
//! core   -> client: VoiceInbound { session_id, event }       (ordered, lossless)
//! client -> engine: VoiceDirective (VoiceEngine::submit)     (bounded, Busy when full)
//! engine -> client: VoiceOutput { owner, kind }              (bounded, lossless)
//! engine -> screen: Picture per VideoView                    (newest only, section 9.6)
//! ```
//!
//! The client's router drops every inbound event and output that does not
//! match the current [`VoiceOwner`].

mod engine;
#[cfg(any(test, feature = "test-support"))]
mod fake;
#[cfg(any(test, feature = "test-support"))]
mod fake_video;
mod rights;
mod types;
mod video;

pub use engine::{
    EngineBusy, OutputClosed, VOICE_QUEUE_CAPACITY, VoiceEngine, VoiceOutputReceiver,
    VoiceOutputSender, output_channel,
};
#[cfg(any(test, feature = "test-support"))]
pub use fake::{FakeVoiceEngine, MemoryPinBook, TEST_IDENTITY_PUBLIC, test_security};
#[cfg(any(test, feature = "test-support"))]
pub use fake_video::FakePictures;
pub use rights::ShareRights;
pub use types::{
    AppIcon, AudioProcessing, CallOwnership, CallSecurity, CameraProblem, CameraQuality,
    CameraState, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus,
    DisconnectReason, E2eeFailure, EngineState, IdentitySecret, JoinAttempt, KeyRole, MicLevel,
    OutboundSignal, PeerAnnounce, PeerOffer, PeerSecurity, PeerTrust, PeerVolume, PinBook, PinRead,
    PinWrite, ScreenPreview, ScreenShare, ScreenShareProblem, ScreenShareState, ScreenSource,
    Sensitivity, ShareMode, ShareQuality, ShareableScreen, SharedSound, SoundApp, SoundAppId,
    SoundShareProblem, SoundShareState, SoundSource, SoundTarget, TalkGate, Traffic, VideoFormat,
    VideoSettings, VoiceDirective, VoiceError, VoiceInbound, VoiceInboundEvent, VoiceOutput,
    VoiceOutputKind, VoiceOwner, VoiceParticipant, VoiceStats, VoiceToken,
};
pub use video::{
    Arrived, Draw, Picture, PictureSize, VideoFeed, VideoKind, VideoSource, VideoStage, VideoState,
    VideoView, VideoViews, video_channel,
};
