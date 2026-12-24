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
    os::programs()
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
        assert_eq!(os::start_ticks(stat), Some(123_456));
        assert_eq!(os::start_ticks("1 (init) S 0"), None);
        assert_eq!(os::start_ticks("nothing"), None);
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
            os::read(&root, uid, 100).unwrap(),
            [Program {
                paths: vec!["/usr/bin/obs".into()],
                command: "/usr/bin/obs --minimize".into(),
                started_at_ms: Some(1_005_000),
            }]
        );
        assert_eq!(os::read(&root, uid + 1, 100).unwrap(), []);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
