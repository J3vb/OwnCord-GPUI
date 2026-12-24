//! System-wide input idle time, for auto-idle (the current client's
//! `src-tauri/src/idle.rs`).
//!
//! A window only sees input aimed at itself, so on its own it would turn
//! someone Idle while they work in another app. This asks the OS how long it
//! has been since the last keyboard or mouse input anywhere, and answers
//! `None` where the OS cannot say; the app then falls back to input in its
//! own windows.
//!
//! - Windows: `GetLastInputInfo`.
//! - Linux: over the session bus, GNOME's `org.gnome.Mutter.IdleMonitor`,
//!   then `org.freedesktop.ScreenSaver.GetSessionIdleTime` (KDE on X11).
//!   Both answer in milliseconds. Wayland desktops with neither answer
//!   `None` (the current client also tries `ext-idle-notify-v1`; not here
//!   yet).
//! - Anything else: `None`.
//!
//! Runs on tokio (the Linux calls are bounded by a timeout).

use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(not(any(windows, target_os = "linux")))]
use other as os;

/// Time since the last keyboard or mouse input on the system, or `None`
/// when the OS cannot say.
pub async fn system_idle() -> Option<Duration> {
    os::platform_idle().await
}

/// Milliseconds between two `GetTickCount` readings, which wrap every 49.7
/// days: the difference is taken modulo 2^32. An input stamped a moment
/// after `now` was read (a difference past half the range) is 0.
#[cfg(any(windows, test))]
fn ticks_since(now: u32, last_input: u32) -> u64 {
    let d = now.wrapping_sub(last_input);
    if d > u32::MAX / 2 { 0 } else { u64::from(d) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_differences_survive_the_wrap() {
        assert_eq!(ticks_since(10, 4), 6);
        assert_eq!(ticks_since(5, u32::MAX - 4), 10);
        assert_eq!(ticks_since(10, 12), 0, "input stamped after the read");
    }
}
