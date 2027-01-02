//! `owncord-voice-api` (L1).
//!
//! Owns: The `VoiceEngine` trait and its value types: `VoiceDirective`,
//! `VoiceInboundEvent`, `VoiceOutput`, `VoiceOwner`, `CallOwnership`, device and
//! stats types; the views that carry pictures to the screen; a
//! `FakeVoiceEngine` behind a `test-support` feature.
//!
//! Never: No implementation of the engine.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Design: section
//! 9.2 (call ownership and routing), section 3.3 (queues), D-13.
//!
//! Enums that grow are `#[non_exhaustive]`, so adding a variant does not
//! break callers.
//!
//! Data flow (section 9.2):
//!
//! ```text
//! core   -> client: VoiceSignal of owncord-core               (ordered, lossless)
//! client -> engine: VoiceDirective (VoiceEngine::submit)     (bounded, Busy when full)
//! engine -> client: VoiceOutput { owner, kind }              (bounded, lossless)
//! engine -> screen: Picture per VideoView                    (newest only, section 9.6)
//! ```
//!
//! The client's router drops every inbound event and output that does not
//! match the current [`VoiceOwner`].

mod call;
mod camera;
mod devices;
mod directive;
mod engine;
#[cfg(any(test, feature = "test-support"))]
mod fake;
#[cfg(any(test, feature = "test-support"))]
mod fake_video;
mod output;
mod rights;
mod screen;
mod security;
mod share_test;
mod sound;
mod video;

pub use call::{
    CallOwnership, DisconnectReason, EngineState, JoinAttempt, KeyRole, Traffic, VoiceOwner,
    VoiceParticipant, VoiceStats, VoiceToken,
};
pub use camera::{
    CameraFacts, CameraFlow, CameraProblem, CameraQuality, CameraState, HeldBack, VideoFormat,
    VideoRules, VideoSettings,
};
pub use devices::{
    AudioProcessing, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus,
    Facing, MicLevel, MicPreview, Sensitivity, TalkGate,
};
pub use directive::{VoiceDirective, VoiceInboundEvent};
pub use engine::{
    EngineBusy, OutputClosed, VOICE_QUEUE_CAPACITY, VoiceEngine, VoiceOutputReceiver,
    VoiceOutputSender, output_channel,
};
#[cfg(any(test, feature = "test-support"))]
pub use fake::{FakeVoiceEngine, MemoryPinBook, TEST_IDENTITY_PUBLIC, test_security};
#[cfg(any(test, feature = "test-support"))]
pub use fake_video::FakePictures;
pub use output::{OutboundSignal, VoiceError, VoiceOutput, VoiceOutputKind};
pub use rights::ShareRights;
pub use screen::{
    ScreenPreview, ScreenShare, ScreenShareProblem, ScreenShareState, ScreenSource, ShareMode,
    ShareQuality, ShareableScreen,
};
pub use security::{
    CallSecurity, E2eeFailure, IdentitySecret, PeerAnnounce, PeerOffer, PeerSecurity, PeerTrust,
    PinBook, PinRead, PinWrite,
};
pub use share_test::{GivesWay, ShareTest};
pub use sound::{
    AppIcon, PeerVolume, SharedSound, SoundApp, SoundAppId, SoundShareProblem, SoundShareState,
    SoundSource, SoundTarget,
};
pub use video::{
    Arrived, Draw, InfoWatch, Picture, PictureSize, StreamCopy, StreamInfo, StreamLimit, VideoFeed,
    VideoKind, VideoSource, VideoStage, VideoState, VideoView, VideoViews, video_channel,
};
