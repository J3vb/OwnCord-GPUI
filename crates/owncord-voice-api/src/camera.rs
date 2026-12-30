//! This client's camera: its settings, its state and why it is off.

use std::sync::Arc;
use std::time::Duration;

use crate::video::PictureSize;

/// How large and how often this client's camera is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CameraQuality {
    /// 360p, 15 pictures a second.
    Low,
    /// 720p, 30 pictures a second.
    #[default]
    Medium,
    /// 1080p, 30 pictures a second.
    High,
    /// What the camera gives, up to 4K, 30 pictures a second.
    Source,
}

/// A video format to send in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoFormat {
    /// VP8: every client shows it.
    Vp8,
    /// H.264.
    H264,
    /// VP9.
    Vp9,
}

impl VideoFormat {
    /// Its name in a `video_decode` list.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Vp8 => "vp8",
            Self::H264 => "h264",
            Self::Vp9 => "vp9",
        }
    }
}

/// How this client's video is sent. One set for every call; a change applies
/// to a running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoSettings {
    /// The camera's.
    pub camera: CameraQuality,
    /// The format to send in; `None` lets the engine choose. While someone in
    /// the call cannot show it, VP8 is sent.
    pub format: Option<VideoFormat>,
}

/// What the server says of the video in its calls; a call starts with the
/// default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoRules {
    /// The most a person may send, in bit/s (`0`: no limit).
    pub cap: u64,
    /// The media server adds repair packets to received video while packets
    /// get lost.
    pub repair: bool,
}

/// This client's camera in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CameraState {
    /// Off.
    #[default]
    Off,
    /// Turned on; nobody gets it yet (it opens, or the call has no media
    /// connection).
    Starting,
    /// It is sent.
    On,
}

/// Whether the pictures of a camera that is [`CameraState::On`] go out, for
/// the diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CameraFlow {
    /// None went out for a while, though somebody watches.
    Stalled(CameraFacts),
    /// They go out again.
    Resumed {
        /// How.
        facts: CameraFacts,
        /// How long none went out.
        gap: Duration,
    },
    /// It is sent in so many sizes now; `0`: nobody watches.
    Copies(u32),
}

/// How a camera is sent. The size, the rate and the encoder are those of the
/// largest copy that somebody watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraFacts {
    /// The pictures of all copies since the start.
    pub frames_sent: u64,
    /// The name libwebrtc gives its encoder.
    pub encoder: Option<Arc<str>>,
    /// The encoder says that it saves power: a graphics card's.
    pub hardware: bool,
    /// What the encoder says holds it back.
    pub held_back: HeldBack,
    /// The size.
    pub size: PictureSize,
    /// The pictures a second.
    pub fps: u32,
    /// In how many sizes it is sent.
    pub copies: u32,
}

/// What an encoder says holds it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBack {
    /// Nothing.
    No,
    /// The computer.
    Computer,
    /// The connection.
    Upload,
    /// Something else.
    Other,
}

/// Why the camera is off although it was turned on, or shows no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CameraProblem {
    /// No camera is connected.
    NoCamera,
    /// The OS or its privacy settings keep the app from it.
    Denied,
    /// Another app uses it.
    Busy,
    /// Parts of the system it needs are not installed.
    Unsupported,
    /// It was unplugged or stopped.
    Stopped,
    /// It could not be used for another reason.
    Failed,
    /// The media server takes no camera from this user now (no permission,
    /// the AFK channel, a timeout).
    NotAllowed,
    /// It could not be sent to the call.
    NotSent,
}
