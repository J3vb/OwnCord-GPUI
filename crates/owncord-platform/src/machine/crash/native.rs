//! The handler that writes the line.

use std::fs::File;
use std::io::{self, Cursor, Write as _};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crash_handler::{CrashContext, CrashEventResult, CrashHandler, make_crash_event};

use super::{name, note_file};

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
        let file = note_file(path)?;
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
