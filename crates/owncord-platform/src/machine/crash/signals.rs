//! The handler for iOS, where `crash-handler` does not build. Rust gives its
//! threads no second stack there, so the thread that installs the handler gets
//! one of ours: that one, the main thread, is noted too when it ran out of
//! stack. Another thread that does ends without a line.

use std::ffi::c_int;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use super::{note_file, write_line};

/// What ends a process that did something wrong.
const SIGNALS: [c_int; 6] = [
    libc::SIGILL,
    libc::SIGTRAP,
    libc::SIGABRT,
    libc::SIGBUS,
    libc::SIGFPE,
    libc::SIGSEGV,
];

/// What iOS advises, in bytes (`SIGSTKSZ`).
const SECOND_STACK: usize = 128 * 1024;

/// The file for the line; reading it takes no lock.
static FILE: OnceLock<File> = OnceLock::new();

/// The handler. It stays for as long as the process.
#[derive(Debug)]
pub struct CrashNote;

impl CrashNote {
    /// Empties the file at `path`, which only this user can read, and keeps
    /// it open for the line. One per process.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or a handler is there already.
    pub fn install(path: &Path) -> io::Result<Self> {
        let file = note_file(path)?;
        if FILE.set(file).is_err() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        second_stack()?;
        SIGNALS.into_iter().try_for_each(catch)?;
        Ok(Self)
    }
}

/// Gives this thread a stack for the handler to run on. It stays for as long
/// as the handler.
fn second_stack() -> io::Result<()> {
    let stack = Box::leak(vec![0_u8; SECOND_STACK].into_boxed_slice());
    let stack = libc::stack_t {
        ss_sp: stack.as_mut_ptr().cast(),
        ss_flags: 0,
        ss_size: stack.len(),
    };
    // SAFETY: the memory is never freed and nothing else uses it.
    if unsafe { libc::sigaltstack(&raw const stack, std::ptr::null_mut()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn catch(signal: c_int) -> io::Result<()> {
    // SAFETY: plain data, for which all zeroes is a valid value.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = noted as extern "C" fn(c_int) as libc::sighandler_t;
    // Once only: after it the system ends the process and makes its own
    // record, as it would have without this.
    action.sa_flags = libc::SA_RESETHAND | libc::SA_ONSTACK;
    // SAFETY: `action` lives for the call, and `noted` may run at any moment
    // on any thread.
    let done = unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Runs in a process that is coming down: it takes no lock and allocates
/// nothing. What went wrong goes wrong again when it returns.
extern "C" fn noted(signal: c_int) {
    if let Some(file) = FILE.get() {
        write_line(file, signal.cast_unsigned(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::Command;

    const TEST: &str = "OWNCORD_TEST_SIGNAL_FILE";
    const HOW: &str = "OWNCORD_TEST_SIGNAL";

    #[expect(unconditional_recursion, reason = "it runs out of stack")]
    fn deeper(n: [u64; 64]) -> u64 {
        std::hint::black_box(deeper(std::hint::black_box(n))) + n[0]
    }

    /// Takes away the second stack that Rust gives to a thread on Linux, as
    /// there is none on iOS.
    fn without_a_second_stack() {
        let none = libc::stack_t {
            ss_sp: std::ptr::null_mut(),
            ss_flags: libc::SS_DISABLE,
            ss_size: SECOND_STACK,
        };
        // SAFETY: no handler runs on it now.
        let done = unsafe { libc::sigaltstack(&raw const none, std::ptr::null_mut()) };
        assert_eq!(done, 0);
    }

    // The crash is real, so it happens in a second process: this test
    // program started again.
    #[test]
    fn a_crash_is_noted_and_still_ends_the_process() {
        if let Some(path) = std::env::var_os(TEST) {
            without_a_second_stack();
            let _note = CrashNote::install(path.as_ref()).unwrap();
            assert!(CrashNote::install(path.as_ref()).is_err(), "one only");
            if std::env::var_os(HOW).is_some_and(|how| how == "stack") {
                deeper([1; 64]);
            }
            std::process::abort();
        }
        for (how, name, signal) in [
            ("abort", "SIGABRT", libc::SIGABRT),
            ("stack", "SIGSEGV", libc::SIGSEGV),
        ] {
            let path = std::env::temp_dir().join(format!("oc-{how}-{}.txt", std::process::id()));
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "machine::crash::signals::tests::a_crash_is_noted_and_still_ends_the_process",
                ])
                .envs([(TEST, path.as_os_str()), (HOW, how.as_ref())])
                .status()
                .unwrap();
            let line = std::fs::read_to_string(&path).unwrap();
            assert!(line.starts_with(&format!("code={name} at=")), "{line}");
            assert!(line.ends_with('\n'), "{line}");
            assert_eq!(status.signal(), Some(signal), "{how}");
            assert!(crate::is_owner_only(&path).unwrap());
            std::fs::remove_file(&path).unwrap();
        }
    }
}
