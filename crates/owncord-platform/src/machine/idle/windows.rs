//! Windows: `GetLastInputInfo`.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/idle.rs`.

use std::time::Duration;

use super::ticks_since;

pub(super) async fn platform_idle() -> Option<Duration> {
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
