//! One line in a file when native code brings the process down: a signal on
//! Linux, an unhandled exception on Windows (D-353). A panic is not one; the
//! app's panic hook writes that. The system's own record of the crash (a core
//! dump, Windows Error Reporting) is made as without this. iOS has only that
//! record: the handler does not build there.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

#[cfg(not(target_os = "ios"))]
mod native;
#[cfg(target_os = "ios")]
mod other;

#[cfg(not(target_os = "ios"))]
pub use native::CrashNote;
#[cfg(target_os = "ios")]
pub use other::CrashNote;

/// The emptied file at `path`, which only this user can read.
fn note_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    crate::restrict_to_owner(path)?;
    Ok(file)
}

/// The name of a crash: a signal's number, or a Windows exception code.
/// Empty for one that has none here.
#[must_use]
pub fn name(code: u32) -> &'static str {
    match code {
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        11 => "SIGSEGV",
        0x8000_0003 => "BREAKPOINT",
        0xC000_0005 => "ACCESS_VIOLATION",
        0xC000_0006 => "IN_PAGE_ERROR",
        0xC000_001D => "ILLEGAL_INSTRUCTION",
        0xC000_0094 => "INTEGER_DIVIDE_BY_ZERO",
        0xC000_00FD => "STACK_OVERFLOW",
        0xC000_0374 => "HEAP_CORRUPTION",
        0xC000_0409 => "FAST_FAIL",
        0xE06D_7363 => "CPP_EXCEPTION",
        _ => "",
    }
}
