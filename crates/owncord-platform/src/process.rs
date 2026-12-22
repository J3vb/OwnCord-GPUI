//! This process: the memory it uses, where its error output goes, and a
//! message shown without a window of our own (a start that failed).

use std::path::Path;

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

/// Sends what this process and the libraries in it write to standard error
/// into the file `path`, which is emptied first, unless a terminal shows
/// it. Returns whether it goes there now.
///
/// Linux only: a Windows program without a console has no error output that
/// a library's C runtime would follow.
///
/// # Errors
///
/// When the file cannot be opened, kept to its owner or put in place.
#[cfg(target_os = "linux")]
pub fn errors_to_file(path: &Path) -> std::io::Result<bool> {
    use std::io::IsTerminal as _;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    if std::io::stderr().is_terminal() {
        return Ok(false);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    crate::restrict_to_owner(path)?;
    // SAFETY: both are open descriptors of this process; dup2 replaces
    // standard error in one step and `file` closes only its own number.
    if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(true)
}

/// See the Linux one; here the error output stays as it is.
///
/// # Errors
///
/// None.
#[cfg(not(target_os = "linux"))]
pub fn errors_to_file(_: &Path) -> std::io::Result<bool> {
    Ok(false)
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

    eprintln!("{title}\n{text}");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_in_use_is_a_sane_number() {
        let mib = memory_mib().unwrap();
        assert!((1..100_000).contains(&mib), "{mib}");
    }
}
