//! Windows: the crash and hang records of the Application event log.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/system_crash_report.rs`.

use std::process::Command;

use super::{SystemRecord, answer};

pub(super) fn read(_: u32, _: i64) -> SystemRecord {
    use std::os::windows::process::CommandExt as _;
    use std::path::PathBuf;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The names of the sources are the same in every language of Windows.
    const CRASHES: &str = "/q:*[System[(Provider[@Name='Application Error'] or \
        Provider[@Name='Application Hang']) and (EventID=1000 or EventID=1002) \
        and TimeCreated[timediff(@SystemTime) <= 2592000000]]]";
    // By its full path, so nothing beside our program is run instead.
    let Some(root) = std::env::var_os("SystemRoot") else {
        return SystemRecord::default();
    };
    let mut command = Command::new(PathBuf::from(root).join(r"System32\wevtutil.exe"));
    command
        .args(["qe", "Application", CRASHES, "/f:xml", "/rd:true", "/c:100"])
        .creation_flags(CREATE_NO_WINDOW);
    SystemRecord {
        event_log: answer(command),
        ..SystemRecord::default()
    }
}
