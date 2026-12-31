//! Starting the app when the user signs in to the computer (D-360): a value
//! under the user's `Run` key on Windows, an entry in the autostart folder
//! on Linux. The state is the system's: it is read back, never remembered.

use std::io;
use std::path::Path;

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

/// What the login entry passes along: this start came from the system, not
/// from the user.
pub const MINIMIZED_ARG: &str = "--minimized";

/// Whose login entry it is.
#[derive(Debug, Clone, Copy)]
pub struct LoginEntry<'a> {
    /// The app id: the Linux entry's file name.
    pub app_id: &'a str,
    /// The name the system shows for it.
    pub display_name: &'a str,
    /// The Windows value's name.
    pub value_name: &'a str,
}

/// Whether the app starts at login. An entry that the user turned off with
/// the system's own tools counts as off. Blocking, like the others here.
///
/// # Errors
///
/// The OS error when the entry cannot be read.
pub fn is_on(entry: LoginEntry<'_>) -> io::Result<bool> {
    os::is_on(entry)
}

/// Writes the entry for `exe`, or removes it.
///
/// # Errors
///
/// The OS error when the system refuses the change.
pub fn set(entry: LoginEntry<'_>, exe: &Path, on: bool) -> io::Result<()> {
    if on {
        os::add(entry, exe)
    } else {
        os::remove(entry)
    }
}

/// Points an entry whose program is gone (an app that was moved or replaced)
/// at `exe`; returns whether it did. An entry that still starts something is
/// the user's own, and none is ever made here.
///
/// # Errors
///
/// The OS error when the entry cannot be read or written.
pub fn repair(entry: LoginEntry<'_>, exe: &Path) -> io::Result<bool> {
    os::repair(entry, exe)
}
