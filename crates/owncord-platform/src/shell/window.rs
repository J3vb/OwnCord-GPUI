//! What a window without a title bar needs from the OS and GPUI does not
//! offer: staying over the others, and on Windows a move that a drag inside
//! the window starts.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use crate::taskbar::NativeWindow;

/// Why a window request failed.
#[derive(Debug, thiserror::Error)]
#[error("the window request failed: {0}")]
pub struct WindowError(String);

/// Whether [`keep_above`] can work here. On X11 that asks the window
/// manager, so ask once per window. Wayland has no such request, so it has
/// no [`NativeWindow`] either.
pub fn can_keep_above(window: NativeWindow) -> bool {
    #[cfg(target_os = "linux")]
    return linux::can_keep_above(window);
    #[cfg(windows)]
    {
        let NativeWindow::Win32(_) = window;
        true
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = window;
        false
    }
}

/// Keeps `window` over the others, or no longer.
///
/// # Errors
///
/// When the OS or the window manager refuses it.
pub fn keep_above(window: NativeWindow, on: bool) -> Result<(), WindowError> {
    #[cfg(target_os = "linux")]
    return linux::keep_above(window, on);
    #[cfg(windows)]
    return windows::keep_above(window, on);
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (window, on);
        Err(WindowError("not on this system".into()))
    }
}

/// Lets the pointer, which presses `window` now, move it. Returns at once;
/// the move ends when the button is released.
///
/// # Errors
///
/// When the OS refuses it.
#[cfg(windows)]
pub fn start_move(window: NativeWindow) -> Result<(), WindowError> {
    windows::start_move(window)
}
