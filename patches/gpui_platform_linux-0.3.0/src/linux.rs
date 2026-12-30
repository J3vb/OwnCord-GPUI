// Modified for OwnCord-GPUI (see patches/README.md): an activation token
// another process handed over can be offered to the windows; a picture on the
// clipboard is read beside the UI thread (`offered_picture`).

mod dispatcher;
mod display_connection;
mod headless;
mod keyboard;
mod offered_picture;
mod platform;
#[cfg(any(feature = "wayland", feature = "x11"))]
mod power;
mod system_notifications;
#[cfg(any(feature = "wayland", feature = "x11"))]
mod text_system;
#[cfg(feature = "wayland")]
mod wayland;
#[cfg(feature = "x11")]
mod x11;

#[cfg(any(feature = "wayland", feature = "x11"))]
mod xdg_desktop_portal;

pub use dispatcher::*;
pub(crate) use display_connection::{Backend, DisplayConnection, select_backend};
pub(crate) use headless::*;
pub(crate) use keyboard::*;
pub(crate) use offered_picture::*;
pub(crate) use platform::*;
#[cfg(any(feature = "wayland", feature = "x11"))]
pub(crate) use text_system::*;
#[cfg(feature = "wayland")]
pub(crate) use wayland::*;
#[cfg(feature = "x11")]
pub(crate) use x11::*;

use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use gpui::WindowingModes;

/// Returns the default platform implementation for the current OS.
///
/// A windowed platform connects to the display server the process environment names, or starts
/// headless when it names none, and can switch between those modes later. A headless platform
/// stays headless.
pub fn current_platform(headless: bool) -> Rc<dyn gpui::Platform> {
    if headless || std::env::var_os("GPUI_HEADLESS").is_some() {
        linux_platform(WindowingModes::HEADLESS)
    } else {
        linux_platform(WindowingModes::all())
    }
}

/// Returns a platform that may switch among `allowed_modes`.
///
/// It starts windowed in the process's own environment, or headless if that names no allowed
/// display server. Set another initial mode with [`gpui::Application::with_windowing`].
pub fn linux_platform(allowed_modes: WindowingModes) -> Rc<dyn gpui::Platform> {
    Rc::new(LinuxPlatform::new(allowed_modes))
}

static ACTIVATION_TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// Offers the `xdg_activation_v1` token the desktop gave for a click outside our windows (a
/// notification, a link another launch forwarded). The next window that is activated or opened
/// under Wayland uses it once; X11 has no use for it. A newer token replaces one still waiting.
pub fn offer_activation_token(token: Option<String>) {
    *ACTIVATION_TOKEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = token;
}

#[cfg_attr(not(feature = "wayland"), allow(dead_code))]
pub(crate) fn take_activation_token() -> Option<String> {
    ACTIVATION_TOKEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

#[cfg(test)]
mod activation_token_tests {
    use super::*;

    #[test]
    fn the_newest_token_is_used_once() {
        offer_activation_token(Some("a".into()));
        offer_activation_token(Some("b".into()));
        assert_eq!(take_activation_token().as_deref(), Some("b"));
        assert_eq!(take_activation_token(), None);
    }
}
