//! Keeps the threads of this process off realtime scheduling.
//!
//! - Linux: see `linux.rs`.
//! - Anything else: nothing to do.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(not(target_os = "linux"))]
mod other;
#[cfg(not(target_os = "linux"))]
use other as os;

/// Refuses realtime scheduling to the threads this process starts from now
/// on. For `main`, before it starts any. Answers what was found and done, for
/// the log, or `None` where there is nothing to do; a failure leaves the
/// process as it was.
#[must_use]
pub fn refuse() -> Option<String> {
    os::refuse()
}
