//! What the system's record says about a run of ours that ended without a
//! word (UI-129, D-353). Only what is about the crash comes out: a program or
//! library by its file name, no user, computer or folder.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/system_crash_report.rs` and its `windows_events.rs`.

mod windows_events;

use serde::Serialize;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// It crashed.
    Crashed,
    /// Its window did not answer any more and it was ended.
    Froze,
    /// The computer ran out of memory and the system ended it.
    OutOfMemory,
    /// It is not known: ended from outside, a shutdown, a power cut.
    Unknown,
}

/// The run asked about.
#[derive(Debug, Clone, Copy)]
pub struct Ended<'a> {
    /// Its process id.
    pub pid: u32,
    /// Its last sign of life, Unix seconds.
    pub seen: i64,
    /// The file name of its program.
    pub program: &'a str,
}

/// The most lines of a stack kept.
const STACK_LINES: usize = 40;

/// What the texts of the system say: how the run ended, when they tell, and
/// the lines for a report.
#[must_use]
pub fn read_record(
    run: Ended<'_>,
    core_dump: &str,
    kernel: &str,
    event_log: &str,
) -> (Option<Ending>, Vec<String>) {
    let mut lines = core_dump_lines(core_dump);
    let mut ending = (!lines.is_empty()).then_some(Ending::Crashed);
    for line in kernel.lines() {
        if line.contains(&format!("Killed process {} ", run.pid)) {
            // The numbers behind it are about the whole computer.
            lines.push(format!(
                "the system was out of memory and ended {}",
                run.pid
            ));
            ending = ending.or(Some(Ending::OutOfMemory));
        } else if is_our_fault(line, run) {
            lines.push(line.trim().to_owned());
            ending = ending.or(Some(Ending::Crashed));
        }
    }
    if let Some(record) = windows_events::find(event_log, run) {
        ending = ending.or(Some(record.ending));
        lines.push(record.line);
    }
    (ending, lines)
}

/// `coredumpctl info` holds the user, the command line and the computer;
/// only the signal and the stack are taken.
fn core_dump_lines(text: &str) -> Vec<String> {
    let mut stack = false;
    text.lines()
        .map(str::trim)
        .filter(|line| {
            stack |= line.starts_with("Stack trace of thread");
            line.starts_with("Signal:") || stack && (line.starts_with('#') || line.ends_with(':'))
        })
        .take(STACK_LINES)
        .map(str::to_owned)
        .collect()
}

/// A line about a crash names the thread and its id. Ours are called after
/// the program or start with `oc-`; another program's crash is not ours to
/// report.
fn is_our_fault(line: &str, run: Ended<'_>) -> bool {
    let crash = ["segfault at", "general protection", "traps:"];
    // The system cuts a name at 15 bytes.
    let name = run.program.get(..15).unwrap_or(run.program);
    let line = line.trim().trim_start_matches("traps: ");
    crash.iter().any(|c| line.contains(c))
        && (line.starts_with("oc-")
            || (!name.is_empty() && line.starts_with(name))
            || line.contains(&format!("[{}]", run.pid)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: Ended<'_> = Ended {
        pid: 4120,
        seen: 1_000,
        program: "owncord-native",
    };

    #[test]
    fn a_core_dump_gives_its_signal_and_stack_only() {
        let dump = "           PID: 4120 (owncord-native)\n\
             UID: 1000 (someone)\n\
             Signal: 11 (SEGV)\n\
             Command Line: /home/someone/owncord-native\n\
             Hostname: laptop\n\
             Message: Process 4120 (owncord-native) of user 1000 dumped core.\n\n\
             Module /home/someone/x.so without build-id.\n\
             Stack trace of thread 4133:\n\
             #0  0x00007f libwebrtc (owncord-native + 0x123)\n";
        let (ending, lines) = read_record(RUN, dump, "", "");
        assert_eq!(ending, Some(Ending::Crashed));
        assert_eq!(
            lines,
            [
                "Signal: 11 (SEGV)",
                "Stack trace of thread 4133:",
                "#0  0x00007f libwebrtc (owncord-native + 0x123)"
            ]
        );
    }

    #[test]
    fn the_kernel_tells_on_our_own_process_only() {
        let kernel = "wlan0: link up\n\
             oc-screen[4133]: segfault at 0 ip 00007f sp 00007f error 4 in libpipewire-0.3.so\n\
             firefox[7]: segfault at 0 ip 1\n\
             Out of memory: Killed process 7 (firefox) total-vm:1kB\n";
        let (ending, lines) = read_record(RUN, "", kernel, "");
        assert_eq!((ending, lines.len()), (Some(Ending::Crashed), 1));
        let kernel = "Out of memory: Killed process 4120 (owncord-native) total-vm:1kB";
        let (ending, _) = read_record(RUN, "", kernel, "");
        assert_eq!(ending, Some(Ending::OutOfMemory));
        assert_eq!(read_record(RUN, "", "", ""), (None, Vec::new()));
    }
}
