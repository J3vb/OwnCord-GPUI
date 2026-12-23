//! The user's running programs, for streamer mode's OBS check: where each one
//! is, how it was started and when. The caller decides what they mean; nothing
//! here is kept or logged.
//!
//! - Windows: a Toolhelp snapshot, and `QueryFullProcessImageNameW` with
//!   limited query rights for each path, as Task Manager reads them. The
//!   command line is not read: that takes the right to read the memory of
//!   other processes, which software against cheating in games objects to.
//! - Linux: `cmdline`, `exe` and `stat` under `/proc`, of this user's own
//!   processes only.
//! - Anything else: `None`.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/{win,proc_linux}.rs`.

/// One running program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// What it goes by, as the system writes it: the program its command line
    /// names, and its file. Under Wine the first is a Windows path and the
    /// second Wine's own loader. Where the system does not tell the path, its
    /// file name.
    pub paths: Vec<String>,
    /// The whole command line; empty where it is not read.
    pub command: String,
    /// When it started, in Unix milliseconds; `None` where the system does
    /// not say.
    pub started_at_ms: Option<u64>,
}

/// Every program that runs for this user, or `None` when the system cannot
/// list them. Blocking: call it off the UI thread.
#[must_use]
pub fn running_programs() -> Option<Vec<Program>> {
    platform::programs()
}

#[cfg(target_os = "linux")]
mod platform {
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
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    use super::Program;

    /// The longest path asked for, in UTF-16 units.
    const LONGEST_PATH: usize = 32_768;

    /// A handle that is closed with it.
    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by its maker, is valid and is
            // closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub(super) fn programs() -> Option<Vec<Program>> {
        // SAFETY: takes no pointers; the handle is checked below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return None;
        }
        let snapshot = Owned(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).ok()?,
            ..Default::default()
        };
        let mut path = vec![0u16; LONGEST_PATH];
        let mut found = Vec::new();
        // SAFETY: the snapshot is open and `entry` is a writable entry that
        // says its own size.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) } != 0;
        while more {
            // 0 is the system's idle process.
            if entry.th32ProcessID != 0 {
                found.push(program(&entry, &mut path));
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) } != 0;
        }
        Some(found)
    }

    fn program(entry: &PROCESSENTRY32W, path: &mut [u16]) -> Program {
        let end = (entry.szExeFile.iter().position(|c| *c == 0)).unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(entry.szExeFile.get(..end).unwrap_or_default());
        // SAFETY: takes no pointers; the handle is checked below.
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID) };
        let process = (!process.is_null()).then(|| Owned(process));
        Program {
            paths: vec![
                process
                    .as_ref()
                    .and_then(|p| full_path(p, path))
                    .unwrap_or(name),
            ],
            command: String::new(),
            started_at_ms: process.as_ref().and_then(started),
        }
    }

    fn full_path(process: &Owned, path: &mut [u16]) -> Option<String> {
        let mut len = u32::try_from(path.len()).ok()?;
        // SAFETY: the process is open and `path` holds `len` units.
        let ok =
            unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &raw mut len) };
        if ok == 0 {
            return None;
        }
        path.get(..usize::try_from(len).ok()?)
            .map(String::from_utf16_lossy)
    }

    fn started(process: &Owned) -> Option<u64> {
        let mut created = FILETIME::default();
        let (mut exited, mut kernel, mut user) = (created, created, created);
        // SAFETY: the process is open and the four times are writable.
        let ok = unsafe {
            GetProcessTimes(
                process.0,
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        };
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        (ok != 0).then(|| super::filetime_ms(ticks))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    pub(super) fn programs() -> Option<Vec<super::Program>> {
        None
    }
}

/// A Windows time (steps of 100 ns since 1601) in Unix milliseconds.
#[cfg(any(windows, test))]
fn filetime_ms(ticks: u64) -> u64 {
    (ticks / 10_000).saturating_sub(11_644_473_600_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_time_reads_as_unix_time() {
        assert_eq!(filetime_ms(116_444_736_000_000_000), 0);
        assert_eq!(filetime_ms(133_801_632_001_230_000), 1_735_689_600_123);
        assert_eq!(filetime_ms(5), 0, "before 1970");
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_test_is_among_the_running_programs() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_str().unwrap();
        let found = running_programs().unwrap();
        let mine = found
            .iter()
            .find(|p| p.paths.iter().any(|path| path.ends_with(me)))
            .unwrap();
        assert!(mine.started_at_ms.is_some_and(|at| at > 1_600_000_000_000));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_start_is_found_behind_a_name_with_brackets() {
        let stat = "42 (my (odd) game) S 1 42 42 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 7 0 123456 0 0";
        assert_eq!(platform::start_ticks(stat), Some(123_456));
        assert_eq!(platform::start_ticks("1 (init) S 0"), None);
        assert_eq!(platform::start_ticks("nothing"), None);
    }

    /// Edge case: a process that ends while the list is read (its folder is
    /// half gone) is left out, and the others are still found.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_ends_meanwhile_is_left_out() {
        use std::os::unix::fs::MetadataExt as _;

        // `tempfile` is owncord-persist's alone (check-deps).
        let root = std::env::temp_dir().join(format!("oc-programs-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("stat", "cpu 1\nbtime 1000\n");
        write("7/cmdline", "/usr/bin/obs\0--minimize\0");
        write(
            "7/stat",
            "7 (obs) S 1 1 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 500 0",
        );
        write("8/cmdline", "/usr/bin/gone\0");
        write("9/cmdline", "");
        write(
            "9/stat",
            "9 (kworker) S 1 1 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 5 0",
        );
        let uid = std::fs::metadata(&root).unwrap().uid();
        assert_eq!(
            platform::read(&root, uid, 100).unwrap(),
            [Program {
                paths: vec!["/usr/bin/obs".into()],
                command: "/usr/bin/obs --minimize".into(),
                started_at_ms: Some(1_005_000),
            }]
        );
        assert_eq!(platform::read(&root, uid + 1, 100).unwrap(), []);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
