//! Sound in a call: a peer's volume, the sounds people share and the apps
//! whose sound can be shared.

use owncord_proto::UserId;
use std::fmt;
use std::sync::Arc;

/// Per-peer playback volume in percent, `0..=200` (clamped).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerVolume(u16);

impl PeerVolume {
    /// Unity gain.
    pub const DEFAULT: Self = Self(100);

    /// A volume, clamped to `0..=200`.
    pub const fn new(percent: u16) -> Self {
        Self(if percent > 200 { 200 } else { percent })
    }

    /// The percentage.
    pub const fn percent(self) -> u16 {
        self.0
    }
}

/// A sound somebody shares in the call beside their microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SharedSound {
    /// The sound of their shared screen.
    Stream,
    /// The music of one of their apps.
    Music,
}

/// One user's shared sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundSource {
    /// Who shares it.
    pub user: UserId,
    /// Which one.
    pub sound: SharedSound,
}

/// Whose sound on this computer to share.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SoundTarget {
    /// Every app's except this one.
    Everything,
    /// The app a window belongs to.
    Window {
        /// The window, as the system names it.
        window: u64,
        /// The process that owns it.
        process: u32,
    },
    /// An app from [`crate::VoiceEngine::sound_apps`].
    App(SoundAppId),
}

/// Names an app that has the sound output open, while it runs. Only what
/// [`crate::VoiceEngine::sound_apps`] gave means anything.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SoundAppId {
    /// The system's number for it, or 0.
    pub process: u32,
    /// The system's name for it.
    pub program: Arc<str>,
}

/// An app whose sound can be shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundApp {
    /// What names it.
    pub id: SoundAppId,
    /// Its name, as the app gave it (not sanitised).
    pub name: Arc<str>,
    /// Its icon, where the system has one.
    pub icon: Option<AppIcon>,
    /// It plays now.
    pub playing: bool,
}

/// An app's icon, 4 bytes a pixel: red, green, blue, alpha.
#[derive(Clone, PartialEq, Eq)]
pub struct AppIcon {
    /// Pixels from left to right.
    pub width: u32,
    /// Pixels from top to bottom.
    pub height: u32,
    /// The rows from top to bottom.
    pub rgba: Arc<[u8]>,
}

impl fmt::Debug for AppIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AppIcon({}x{})", self.width, self.height)
    }
}

/// What one shared sound of this client does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SoundShareState {
    /// Not shared.
    #[default]
    Off,
    /// Asked for, not sent yet (or again: the call reconnects).
    Starting,
    /// Others can hear it.
    On,
}

/// Why a shared sound of this client stopped by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SoundShareProblem {
    /// The media server takes no such track from this user.
    NotAllowed,
    /// This system cannot give one app's sound.
    Unsupported,
    /// The app is not there (any more).
    AppGone,
    /// The sound could not be captured.
    Failed,
    /// It could not be sent.
    NotSent,
}
