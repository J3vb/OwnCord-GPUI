//! This process: the memory it uses, where its error output goes, and a
//! message shown without a window of our own (a start that failed).

use std::path::PathBuf;

/// The memory this process uses, in MiB: what is in RAM on Linux, the
/// private bytes on Windows. `None` when the system does not say.
#[must_use]
pub fn memory_mib() -> Option<u64> {
    memory_bytes().map(|b| b / (1024 * 1024))
}

#[cfg(target_os = "linux")]
fn memory_bytes() -> Option<u64> {
    // Fields: total, resident, shared, ... in pages.
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf reads one system constant and takes no pointers.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    pages.checked_mul(u64::try_from(page).ok()?)
}

#[cfg(windows)]
fn memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    counters.cb = size;
    // SAFETY: returns a pseudo handle that needs no closing.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: counters is a live, writable PROCESS_MEMORY_COUNTERS and size
    // is its size.
    let ok = unsafe { GetProcessMemoryInfo(me, &raw mut counters, size) };
    (ok != 0)
        .then(|| u64::try_from(counters.PagefileUsage).ok())
        .flatten()
}

/// From which size glibc takes a block straight from the system, and gives it
/// back as soon as it is freed: its own first value.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const LARGE_BLOCK: libc::c_int = 128 * 1024;

/// Makes freed pictures and other large blocks leave this process at once.
/// Left alone, glibc raises the limit to the largest block freed so far, and
/// after one large photo every picture comes from heaps that hardly shrink
/// (G-722). Returns whether the system took it; elsewhere there is nothing
/// to do.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn give_large_blocks_back() -> bool {
    // SAFETY: mallopt takes two numbers and locks glibc's own state.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE_BLOCK) == 1 }
}

/// See the Linux one.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn give_large_blocks_back() -> bool {
    true
}

/// Where standard error goes when no terminal shows it: a file, and the one
/// before it. A small file with only its owner's access.
#[derive(Debug, Clone)]
pub struct ErrorFile {
    /// The file written now.
    pub path: PathBuf,
    /// Its content from before: the last run's, or what was too much.
    pub older: PathBuf,
    /// The size it is closed at.
    pub max: u64,
}

/// Starts this program again, as a new process without arguments. Call it
/// once the instance lock is free.
///
/// # Errors
///
/// When the program did not start.
pub fn start_again() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    let exe = crate::scheme::launcher(&exe);
    std::process::Command::new(exe).spawn().map(drop)
}

impl ErrorFile {
    /// Deletes what was written so far; writing goes on in the same file.
    ///
    /// # Errors
    ///
    /// The first of the two files that could not be emptied; the other is
    /// done all the same.
    pub fn clear(&self) -> std::io::Result<()> {
        let there = |r: std::io::Result<()>| match r {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
        let older = there(std::fs::remove_file(&self.older));
        // Standard error appends, so it goes on at the new end.
        let current = std::fs::OpenOptions::new().write(true).open(&self.path);
        there(current.and_then(|f| f.set_len(0))).and(older)
    }
}

/// Linux only: a Windows program without a console has no error output that
/// a library's C runtime would follow.
#[cfg(target_os = "linux")]
impl ErrorFile {
    /// Sends what this process and the libraries in it write to standard
    /// error into a new file, unless a terminal shows it. Returns whether it
    /// goes there now.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened, kept to its owner or put in place.
    pub fn start(&self) -> std::io::Result<bool> {
        use std::io::IsTerminal as _;

        if std::io::stderr().is_terminal() {
            return Ok(false);
        }
        self.next()?;
        Ok(true)
    }

    /// Goes on in a new file when the one in use is too large. Call it now
    /// and then after [`Self::start`] returned true.
    ///
    /// # Errors
    ///
    /// As [`Self::start`].
    pub fn check_size(&self) -> std::io::Result<()> {
        use std::os::fd::AsFd as _;

        // Asks the file that is written, not its name: a user may have
        // deleted that.
        let written = std::fs::File::from(std::io::stderr().as_fd().try_clone_to_owned()?);
        if written.metadata()?.len() > self.max {
            self.next()?;
        }
        Ok(())
    }

    fn next(&self) -> std::io::Result<()> {
        use std::os::fd::AsRawFd as _;

        let file = self.open_next()?;
        // SAFETY: both are open descriptors of this process; dup2 replaces
        // standard error in one step and `file` closes only its own number.
        if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn open_next(&self) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt as _;

        let full = std::fs::metadata(&self.path).is_ok_and(|m| m.len() > 0);
        let moved = !full || std::fs::rename(&self.path, &self.older).is_ok();
        // Appends: programs started from here write to it too.
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        crate::restrict_to_owner(&self.path)?;
        if !moved {
            file.set_len(0)?;
        }
        Ok(file)
    }
}

/// See the Linux one; here the error output stays as it is.
#[cfg(not(target_os = "linux"))]
impl ErrorFile {
    /// Does nothing.
    ///
    /// # Errors
    ///
    /// None.
    pub fn start(&self) -> std::io::Result<bool> {
        Ok(false)
    }

    /// Does nothing.
    ///
    /// # Errors
    ///
    /// None.
    pub fn check_size(&self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Whether the system has a program that opens files and folders in the
/// user's own apps. GPUI starts it and only logs that it is missing.
#[must_use]
pub fn can_open_files() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("xdg-open").is_file()))
}

/// Shows `text` under `title` in a plain system message and waits until it
/// is closed. For the moments when the app has no window of its own.
#[cfg(windows)]
pub fn show_message(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    let wide = |s: &str| -> Vec<u16> {
        s.encode_utf16()
            .filter(|c| *c != 0)
            .chain(std::iter::once(0))
            .collect()
    };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings end in a zero and live until the call returns;
    // no owner window is given.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// Shows `text` under `title` with the desktop's own message tool, and
/// waits until it is closed; on the error output too, for a start from a
/// terminal.
#[cfg(not(windows))]
pub fn show_message(title: &str, text: &str) {
    use std::process::{Command, Stdio};

    #[expect(clippy::print_stderr, reason = "the terminal is one place to say it")]
    {
        eprintln!("{title}\n{text}");
    }
    let title = format!("--title={title}");
    let tools: [(&str, Vec<String>); 2] = [
        (
            "zenity",
            vec![
                "--error".into(),
                "--no-markup".into(),
                title.clone(),
                format!("--text={text}"),
            ],
        ),
        ("kdialog", vec![title, "--error".into(), text.to_owned()]),
    ];
    for (tool, args) in tools {
        let shown = Command::new(tool)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if shown.is_ok_and(|s| s.success()) {
            return;
        }
    }
}

/// Resolves when the OS asks the process to end: `SIGTERM` on Linux, as at
/// the end of a desktop session. Never resolves elsewhere. Runs on tokio.
pub async fn terminate_requested() {
    #[cfg(target_os = "linux")]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                terminate.recv().await;
                return;
            }
            Err(e) => tracing::warn!(error = %e, "SIGTERM is not watched"),
        }
    }
    std::future::pending().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_in_use_is_a_sane_number() {
        let mib = memory_mib().unwrap();
        assert!((1..100_000).contains(&mib), "{mib}");
    }

    /// After one large block was freed, a smaller one still comes straight
    /// from the system, so that it can go back.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_large_block_that_was_freed_changes_nothing_for_the_next() {
        // SAFETY: mallinfo2 only reads glibc's own numbers.
        let mapped = || unsafe { libc::mallinfo2() }.hblkhd;
        assert!(give_large_blocks_back());
        drop(std::hint::black_box(vec![1_u8; 24 << 20]));
        let before = mapped();
        let picture = std::hint::black_box(vec![1_u8; 12 << 20]);
        assert!(mapped() >= before + (11 << 20));
        drop(picture);
        assert!(mapped() < before + (6 << 20));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_last_error_file_is_kept_when_a_new_one_starts() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("oc-errors-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let errors = ErrorFile {
            path: dir.join("libraries.log"),
            older: dir.join("libraries.1.log"),
            max: 10,
        };
        let text = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
        errors.open_next().unwrap().write_all(b"first").unwrap();
        errors.open_next().unwrap().write_all(b"second").unwrap();
        assert_eq!(text(&errors.older), "first");
        assert_eq!(text(&errors.path), "second");
        // An empty one takes nothing's place.
        drop(errors.open_next().unwrap());
        drop(errors.open_next().unwrap());
        assert_eq!(text(&errors.older), "second");
        assert!(crate::is_owner_only(&errors.path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
