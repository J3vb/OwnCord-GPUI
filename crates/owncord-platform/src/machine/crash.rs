//! One line in a file when native code brings the process down: a signal on
//! Linux and iOS, an unhandled exception on Windows (D-353, D-716). A panic is
//! not one; the app's panic hook writes that. The system's own record of the
//! crash (a core dump, Windows Error Reporting) is made as without this.

use std::fs::{File, OpenOptions};
use std::io::{self, Cursor, Write as _};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(not(target_os = "ios"))]
mod native;
#[cfg(any(target_os = "ios", all(test, target_os = "linux")))]
mod signals;

#[cfg(not(target_os = "ios"))]
pub use native::CrashNote;
#[cfg(target_os = "ios")]
pub use signals::CrashNote;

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

/// Writes the line of a crash at once. Takes no lock and allocates nothing:
/// the process is coming down.
fn write_line(mut file: &File, code: u32, thread: Option<i64>) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let at = now.map_or(0, |t| t.as_secs());
    let mut line = [0; 160];
    let mut out = Cursor::new(&mut line[..]);
    // Each part fits; what could not be written cannot be told here.
    let _ = match name(code) {
        "" => write!(out, "code=0x{code:08X}"),
        name => write!(out, "code={name}"),
    };
    if let Some(thread) = thread {
        let _ = write!(out, " thread={thread}");
    }
    let _ = writeln!(out, " at={at}");
    let end = usize::try_from(out.position()).unwrap_or(0);
    let _ = file.write_all(line.get(..end).unwrap_or_default());
}

/// The name of a crash: a signal's number, or a Windows exception code.
/// Empty for one that has none here.
#[must_use]
pub fn name(code: u32) -> &'static str {
    match code {
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        // Linux's number, and Apple's.
        7 | 10 => "SIGBUS",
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
