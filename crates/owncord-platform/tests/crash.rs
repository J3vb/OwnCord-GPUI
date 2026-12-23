//! A crash in native code leaves its line. The crash is real, so it happens
//! in a second process: this test program started again.

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

use std::process::Command;

use owncord_platform::crash::CrashNote;

const FILE: &str = "OWNCORD_TEST_CRASH_FILE";

#[test]
fn a_native_crash_is_noted_and_still_ends_the_process() {
    if let Some(path) = std::env::var_os(FILE) {
        let _note = CrashNote::install(path.as_ref()).unwrap();
        std::process::abort();
    }
    // `tempfile` is owncord-persist's alone (check-deps).
    let path = std::env::temp_dir().join(format!("oc-crash-{}.txt", std::process::id()));
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_native_crash_is_noted_and_still_ends_the_process",
        ])
        .env(FILE, &path)
        .status()
        .unwrap();
    assert!(!status.success());
    // `abort` is a fast fail on Windows, which no handler sees (the event
    // log has it).
    if cfg!(target_os = "linux") {
        let line = std::fs::read_to_string(&path).unwrap();
        assert!(line.starts_with("code=SIGABRT thread="), "{line}");
        assert!(line.ends_with('\n') && line.contains(" at="), "{line}");
    }
    assert!(owncord_platform::is_owner_only(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
}
