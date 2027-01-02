//! The handler that writes the line.

use std::io;
use std::path::Path;

use crash_handler::{CrashContext, CrashEventResult, CrashHandler, make_crash_event};

use super::{note_file, write_line};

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
                let (code, thread) = facts(context);
                write_line(&file, code, Some(thread));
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

#[cfg(target_os = "linux")]
fn facts(context: &CrashContext) -> (u32, i64) {
    (context.siginfo.ssi_signo, i64::from(context.tid))
}

#[cfg(windows)]
fn facts(context: &CrashContext) -> (u32, i64) {
    let code = context.exception_code.cast_unsigned();
    (code, i64::from(context.thread_id))
}
