//! The tray icon (design note `docs/architecture-notes/platform.md`
//! section 4, D-19, D-42). The adapter draws what it is given and reports
//! clicks and whether a tray host shows it; the menu's content and words
//! come from `owncord-desktop::tray`.

use std::sync::Arc;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{LinuxTray, TrayError};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{TrayError, WindowsTray};

/// What a menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEntryKind {
    /// A click reports [`TrayEvent::Picked`] with this number.
    Pick(u8),
    /// It opens a menu of its own.
    Menu(Vec<TrayEntry>),
}

/// One menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayEntry {
    /// The label, plain text.
    pub label: String,
    /// Whether it can be picked now; greyed out if not.
    pub enabled: bool,
    /// What it does.
    pub kind: TrayEntryKind,
}

/// The tooltip and menu to draw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayState {
    /// The tooltip, plain text.
    pub tooltip: String,
    /// Menu entries, top to bottom.
    pub entries: Vec<TrayEntry>,
    /// The icon to show instead of the one the tray started with (the
    /// unread dot); `None` shows the starting icon.
    pub icon: Option<TrayIcon>,
    /// Short text beside the icon where the tray host shows one (the
    /// AppIndicator label on Linux; Windows has none).
    pub label: Option<String>,
}

/// An icon image, RGBA8, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayIcon {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// What the tray reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// The icon was clicked.
    Clicked,
    /// The menu entry with this number was picked.
    Picked(u8),
    /// Whether a tray host shows the icon now. `false` when the desktop's
    /// tray went away; `true` when it came back.
    Shown(bool),
}

/// Called with each tray event, on the adapter's thread; must not block.
pub type TrayHandler = Arc<dyn Fn(TrayEvent) + Send + Sync>;
