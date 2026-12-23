//! One line in a file when native code brings the process down: a signal on
//! Linux, an unhandled exception on Windows (D-353). A panic is not one; the
//! app's panic hook writes that. The system's own record of the crash (a core
//! dump, Windows Error Reporting) is made as without this.

use std::fs::{File, OpenOptions};
use std::io::{self, Cursor, Write as _};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crash_handler::{CrashContext, CrashEventResult, CrashHandler, make_crash_event};

/// The handler; dropping it takes it away again.
pub struct CrashNote {
    _handler: CrashHandler,
}

impl std::fmt::Debug for CrashNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CrashNote").finish_non_exhaustive()
    }
}

impl CrashNote {
    /// Empties the file at `path`, which only this user can read, and keeps
    /// it open for the line. One per process.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or a handler is there already.
    pub fn install(path: &Path) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        crate::restrict_to_owner(path)?;
        // SAFETY: the closure runs in a process that is coming down. It
        // takes no lock and allocates nothing: it formats numbers and fixed
        // words into a buffer on the stack, reads the clock and writes the
        // buffer once to a file that is open already.
        let event = unsafe {
            make_crash_event(move |context: &CrashContext| {
                write_line(&file, context);
                // Not handled: the system goes on as it would have.
                CrashEventResult::Handled(false)
            })
        };
        let handler = CrashHandler::attach(event).map_err(io::Error::other)?;
        #[cfg(target_os = "linux")]
        handler.set_ptracer(Some(std::process::id()));
        Ok(Self { _handler: handler })
    }
}

fn write_line(mut file: &File, context: &CrashContext) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let at = now.map_or(0, |t| t.as_secs());
    let (code, thread) = facts(context);
    let mut line = [0; 160];
    let mut out = Cursor::new(&mut line[..]);
    // Each part fits; what could not be written cannot be told here.
    let _ = match name(code) {
        "" => writeln!(out, "code=0x{code:08X} thread={thread} at={at}"),
        name => writeln!(out, "code={name} thread={thread} at={at}"),
    };
    let end = usize::try_from(out.position()).unwrap_or(0);
    let _ = file.write_all(line.get(..end).unwrap_or_default());
}

#[cfg(target_os = "linux")]
fn facts(context: &CrashContext) -> (u32, i64) {
    (context.siginfo.ssi_signo, i64::from(context.tid))
}

#[cfg(windows)]
fn facts(context: &CrashContext) -> (u32, i64) {
    let code = context.exception_code.cast_unsigned();
    (code, i64::from(context.thread_id))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn facts(_: &CrashContext) -> (u32, i64) {
    (0, 0)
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
