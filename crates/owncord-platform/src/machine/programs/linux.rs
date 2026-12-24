//! The list on Linux: the processes of this user under `/proc`.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/proc_linux.rs`.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::Program;

pub(super) fn programs() -> Option<Vec<Program>> {
    // SAFETY: geteuid takes nothing and cannot fail.
    let uid = unsafe { libc::geteuid() };
    // SAFETY: sysconf reads one system constant and takes no pointers.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let ticks = u64::try_from(ticks).ok().filter(|t| *t > 0).unwrap_or(100);
    read(Path::new("/proc"), uid, ticks)
}

/// The programs of the user `uid` in the process tree `root`, where a
/// second has `ticks` clock ticks.
pub(super) fn read(root: &Path, uid: u32, ticks: u64) -> Option<Vec<Program>> {
    let booted = booted_ms(root);
    let entries = fs::read_dir(root).ok()?;
    Some(
        entries
            .filter_map(Result::ok)
            .filter(|e| {
                let name = e.file_name();
                name.to_str()
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .filter(|e| e.metadata().is_ok_and(|m| m.uid() == uid))
            .filter_map(|e| program(&e.path(), booted, ticks))
            .collect(),
    )
}

fn program(dir: &Path, booted: Option<u64>, ticks: u64) -> Option<Program> {
    // A kernel thread and a process that ended have an empty command line.
    let line = fs::read(dir.join("cmdline")).ok()?;
    let args: Vec<String> = line
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    let named = args.first()?.clone();
    let file = fs::read_link(dir.join("exe")).ok();
    // One that ended meanwhile has no `stat` left.
    let stat = fs::read_to_string(dir.join("stat")).ok()?;
    let started = start_ticks(&stat)?;
    Some(Program {
        paths: std::iter::once(named)
            .chain(file.map(|f| f.to_string_lossy().into_owned()))
            .collect(),
        command: args.join(" "),
        started_at_ms: booted.map(|at| at + started.saturating_mul(1000) / ticks.max(1)),
    })
}

/// Field 22 of a `stat` line: when it started, in clock ticks since the
/// computer did. The name in field 2 may itself hold spaces and brackets,
/// so the fields count from the last `)`.
pub(super) fn start_ticks(stat: &str) -> Option<u64> {
    let after = stat.get(stat.rfind(')')? + 1..)?;
    after.split_whitespace().nth(19)?.parse().ok()
}

fn booted_ms(root: &Path) -> Option<u64> {
    let stat = fs::read_to_string(root.join("stat")).ok()?;
    let line = stat.lines().find_map(|l| l.strip_prefix("btime "))?;
    line.trim().parse::<u64>().ok()?.checked_mul(1000)
}
