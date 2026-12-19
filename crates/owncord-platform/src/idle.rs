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

/// Longest wait for one D-Bus answer.
#[cfg(target_os = "linux")]
const CALL_TIMEOUT: Duration = Duration::from_millis(500);

/// Time since the last keyboard or mouse input on the system, or `None`
/// when the OS cannot say.
pub async fn system_idle() -> Option<Duration> {
    platform_idle().await
}

#[cfg(windows)]
async fn platform_idle() -> Option<Duration> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).ok()?,
        dwTime: 0,
    };
    // SAFETY: `info` is a live, correctly sized LASTINPUTINFO for the call.
    if unsafe { GetLastInputInfo(&raw mut info) } == 0 {
        return None;
    }
    // SAFETY: GetTickCount takes no arguments and cannot fail.
    let now = unsafe { GetTickCount() };
    Some(Duration::from_millis(ticks_since(now, info.dwTime)))
}

/// Milliseconds between two `GetTickCount` readings, which wrap every 49.7
/// days: the difference is taken modulo 2^32. An input stamped a moment
/// after `now` was read (a difference past half the range) is 0.
#[cfg(any(windows, test))]
fn ticks_since(now: u32, last_input: u32) -> u64 {
    let d = now.wrapping_sub(last_input);
    if d > u32::MAX / 2 { 0 } else { u64::from(d) }
}

#[cfg(target_os = "linux")]
async fn platform_idle() -> Option<Duration> {
    let conn = tokio::time::timeout(CALL_TIMEOUT, zbus::Connection::session())
        .await
        .ok()?
        .ok()?;
    let mutter = call_ms(
        &conn,
        "org.gnome.Mutter.IdleMonitor",
        "/org/gnome/Mutter/IdleMonitor/Core",
        "org.gnome.Mutter.IdleMonitor",
        "GetIdletime",
    )
    .await;
    let ms = match mutter {
        Some(ms) => Some(ms),
        None => {
            call_ms(
                &conn,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "GetSessionIdleTime",
            )
            .await
        }
    };
    ms.map(Duration::from_millis)
}

/// One method call answering a millisecond count (`t` from Mutter, `u`
/// from the ScreenSaver interface).
#[cfg(target_os = "linux")]
async fn call_ms(
    conn: &zbus::Connection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
) -> Option<u64> {
    let call = conn.call_method(Some(service), path, Some(interface), method, &());
    let reply = tokio::time::timeout(CALL_TIMEOUT, call).await.ok()?.ok()?;
    let body = reply.body();
    body.deserialize::<u64>()
        .ok()
        .or_else(|| body.deserialize::<u32>().ok().map(u64::from))
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn platform_idle() -> Option<Duration> {
    None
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
