//! Per-user registration of the `owncord-next://` handler (design note
//! `docs/architecture/platform.md` section 3). The handler starts this
//! binary as `<exe> -- <url>` (DL-3). The current client's `owncord://` is
//! never touched (D-26).

use std::io;
use std::path::Path;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "linux")]
pub(crate) use linux::launcher;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(not(any(windows, target_os = "linux")))]
use other as os;

/// What registration did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// It was already registered for this binary.
    Unchanged,
    /// It was missing or pointed elsewhere and now points here.
    Written,
}

/// What to register.
#[derive(Debug, Clone, Copy)]
pub struct SchemeSpec<'a> {
    /// The URL scheme, without `://`.
    pub scheme: &'a str,
    /// The app id (`.desktop` file name, section 13).
    pub app_id: &'a str,
    /// The name shown in the OS.
    pub display_name: &'a str,
}

/// Registers the handler for the current user when it is missing or points
/// at another binary. Blocking (file and registry I/O): call it off the UI
/// thread.
///
/// # Errors
///
/// The OS error when the registration cannot be read or written.
pub fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
    os::register(spec, exe)
}
