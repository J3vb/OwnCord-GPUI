//! The taskbar badge (design note `docs/architecture-notes/platform.md`
//! section 4): the unread count on the taskbar button (Windows overlay
//! icon) or on the dock's launcher entry (Linux, Unity `LauncherEntry`).
//! The adapter draws what it is given; the count, the label and the image
//! come from `owncord-desktop::badge`.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::LauncherCount;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::set_overlay;

/// A top-level window, as the OS knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeWindow {
    /// A Win32 window handle (`HWND`), as an integer.
    #[cfg(not(target_os = "linux"))]
    Win32(isize),
    /// An X11 window id.
    #[cfg(target_os = "linux")]
    X11(u32),
}

/// Why the badge was not drawn.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TaskbarError {
    /// The image's byte length does not match its size.
    #[error("the badge image's size does not match its data")]
    BadIcon,
    /// The OS refused the change.
    #[error("the taskbar refused the badge: {0}")]
    Refused(String),
}
