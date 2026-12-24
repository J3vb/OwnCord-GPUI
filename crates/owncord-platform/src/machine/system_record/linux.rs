//! Linux: the core dump and the kernel's log.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/system_crash_report.rs`.

use std::process::Command;

use super::{AROUND, SystemRecord, answer};

pub(super) fn read(pid: u32, seen: i64) -> SystemRecord {
    let since = format!("@{}", seen - AROUND);
    let until = format!("@{}", seen + AROUND);
    let pid = pid.to_string();
    let ask = |program: &str, args: &[&str]| {
        let mut command = Command::new(program);
        // A bundled library is ours, not the system program's.
        command.env_remove("LD_LIBRARY_PATH").args(args);
        answer(command)
    };
    SystemRecord {
        // A pid comes back: only a dump from then.
        core_dump: ask(
            "coredumpctl",
            &["info", "--no-pager", "--since", &since, &pid],
        ),
        // Not `-k`, which reads this boot only.
        kernel: ask(
            "journalctl",
            &[
                "_TRANSPORT=kernel",
                "--no-pager",
                "-o",
                "cat",
                "--since",
                &since,
                "--until",
                &until,
            ],
        ),
        event_log: String::new(),
    }
}
