//! Sharing a screen or window: the sources, the settings and what can go
//! wrong.

use std::fmt;
use std::sync::Arc;

use crate::share_test::ShareTest;
use crate::video::PictureSize;

/// A screen or window of this computer, while it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScreenSource {
    /// A whole screen.
    Screen {
        /// The screen, as the system names it.
        monitor: u64,
    },
    /// One window.
    Window {
        /// The window, as the system names it.
        window: u64,
        /// The process that owns it.
        process: u32,
    },
    /// What the user picks in the desktop's own dialog, which opens when the
    /// share starts: some desktops let no app list screens and windows.
    Desktop {
        /// Another number is another question.
        ask: u32,
    },
}

/// A small picture of a screen or window, for the user to pick from.
#[derive(Clone, PartialEq, Eq)]
pub struct ScreenPreview {
    /// Its size.
    pub size: PictureSize,
    /// Blue, green, red and 255 for each pixel, without gaps.
    pub bgra: Vec<u8>,
}

impl fmt::Debug for ScreenPreview {
    /// Without what is on the screen.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenPreview")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// A screen or window that can be shared.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ShareableScreen {
    /// Names it in a [`ScreenShare`].
    pub source: ScreenSource,
    /// The window's title, as its app gave it; empty for a screen.
    pub title: Arc<str>,
    /// The number the system shows for a screen; 0 for a window.
    pub number: u32,
    /// Its size now.
    pub size: PictureSize,
    /// Pictures a second a screen shows, when known.
    pub refresh: Option<u32>,
}

impl fmt::Debug for ShareableScreen {
    /// Without the title, which can say what the user reads.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShareableScreen")
            .field("source", &self.source)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What matters most in a shared screen when the connection is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShareMode {
    /// Sharp text: pictures are left out before they are made smaller.
    #[default]
    Detail,
    /// Smooth games and films: the picture gets smaller first.
    Motion,
}

impl ShareMode {
    /// The size a new share gets when this mode is picked while it had
    /// `quality`: moving pictures keep it, but are not sent in the lowest.
    #[must_use]
    pub const fn quality(self, quality: ShareQuality) -> ShareQuality {
        match (self, quality) {
            (Self::Detail, _) | (_, ShareQuality::Low) => ShareQuality::High,
            (Self::Motion, quality) => quality,
        }
    }

    /// The pictures a second that go with it.
    #[must_use]
    pub const fn fps(self) -> u32 {
        match self {
            Self::Detail => 30,
            Self::Motion => 60,
        }
    }
}

/// How large a shared screen is sent. It is never made larger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShareQuality {
    /// 720p at a low rate.
    Low,
    /// 720p.
    Medium,
    /// 1080p.
    High,
    /// As large as the screen or window is.
    Source,
}

/// A screen to share, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScreenShare {
    /// What to share.
    pub source: ScreenSource,
    /// How large.
    pub quality: ShareQuality,
    /// What matters most.
    pub mode: ShareMode,
    /// The most pictures a second.
    pub fps: u32,
    /// The mouse pointer is seen too.
    pub cursor: bool,
    /// A smaller copy goes out beside it, for who has a slow connection.
    pub copy: bool,
    /// The test mode it goes out in.
    pub test: Option<ShareTest>,
}

/// This client's shared screen in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScreenShareState {
    /// Nothing is shared.
    #[default]
    Off,
    /// Asked for; nobody gets it yet (the capture starts, or the call has no
    /// media connection).
    Starting,
    /// The window shows nothing, as a minimised one does, so the others see
    /// nothing of it: it waits for the user to open it.
    NoPicture,
    /// It is sent.
    On,
}

/// Why this client's shared screen stopped by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScreenShareProblem {
    /// The media server takes no screen from this user now.
    NotAllowed,
    /// This system cannot capture its screen.
    Unsupported,
    /// On Linux: GStreamer has no part that reads PipeWire, which is a
    /// package of its own.
    NoPipeWirePart,
    /// The window was closed or the screen unplugged.
    Gone,
    /// The user picked nothing in the desktop's dialog.
    Declined,
    /// It could not be captured for another reason.
    Failed,
    /// It was sent, and then its capture broke for good.
    Stopped,
    /// It could not be sent to the call.
    NotSent,
}
