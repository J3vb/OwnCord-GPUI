//! What the system wrote down about a process of ours that ended: the core
//! dump and the kernel's log on Linux, the Application event log on Windows.
//! Only the raw text; `owncord-desktop` picks out what a report may hold.
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/system_crash_report.rs`.

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::mpsc::sync_channel;
use std::time::Duration;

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

/// How long a question may take: a big core dump is read slowly.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// The most text read from an answer.
const MAX_ANSWER: u64 = 256 * 1024;

/// What the system has about the process `pid`, last seen at `seen` (Unix
/// seconds). Each part is empty when there is nothing or it may not be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemRecord {
    /// `coredumpctl info`.
    pub core_dump: String,
    /// The kernel's lines from around then.
    pub kernel: String,
    /// The crash and hang records of the event log, as XML.
    pub event_log: String,
}

impl SystemRecord {
    /// Asks the system. Blocking, up to a minute.
    #[must_use]
    pub fn read(pid: u32, seen: i64) -> Self {
        os::read(pid, seen)
    }
}

/// Seconds around the last sign of life that count as "then".
pub const AROUND: i64 = 300;

/// The standard output of `command`; empty when it is not there, refuses or
/// takes too long.
fn answer(mut command: Command) -> String {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return String::new();
    };
    let (tx, rx) = sync_channel(1);
    let reader = child.stdout.take().map(|out| {
        std::thread::Builder::new()
            .name("oc-crash-ask".into())
            .spawn(move || {
                let mut text = Vec::new();
                // What came before an error is still worth having.
                let _ = out.take(MAX_ANSWER).read_to_end(&mut text);
                let _ = tx.send(text);
            })
    });
    let text = match reader {
        Some(Ok(_)) => rx.recv_timeout(ANSWER_WITHIN).unwrap_or_default(),
        _ => Vec::new(),
    };
    // It is done, or it is not waited for any longer.
    let _ = child.kill();
    let _ = child.wait();
    String::from_utf8_lossy(&text).into_owned()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_program_answers_or_is_not_there() {
        let mut echo = Command::new("echo");
        echo.arg("hello");
        assert_eq!(answer(echo), "hello\n");
        assert_eq!(answer(Command::new("owncord-no-such-program")), "");
    }
}
