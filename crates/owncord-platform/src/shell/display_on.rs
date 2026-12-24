//! Keeping the display on while somebody watches something without touching
//! mouse or keyboard: no system notices by itself that a window shows moving
//! pictures.
//!
//! - Windows: a power request for the display and the system.
//! - Linux: over the session bus `org.freedesktop.ScreenSaver`, which GNOME,
//!   KDE and Cinnamon answer, else the desktop portal; on X11 the server's own
//!   timer is held as well.
//! - Anything else: nothing.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// The display stays on until this is dropped.
#[cfg(any(windows, target_os = "linux"))]
#[derive(Debug)]
pub struct DisplayOn {
    _hold: os::Hold,
}

/// A system that is not asked.
#[cfg(not(any(windows, target_os = "linux")))]
#[derive(Debug)]
pub enum DisplayOn {}

impl DisplayOn {
    /// Asks the system to keep the display on for `app`, and says why: some
    /// desktops show both to the user. `None` where nothing took it (logged).
    /// Runs on tokio.
    pub async fn ask(app: &str, reason: &str) -> Option<Self> {
        #[cfg(any(windows, target_os = "linux"))]
        return os::ask(app, reason).await.map(|_hold| Self { _hold });
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (app, reason);
            None
        }
    }
}
