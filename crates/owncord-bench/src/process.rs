//! What the measured process uses, read from the system.

/// This process' own memory in MB: without program files on Linux (G-743),
/// private bytes on Windows (G-322). 0 when it cannot be read.
pub fn own_memory_mb() -> u64 {
    let kb = if cfg!(windows) {
        let ask = format!(
            "(Get-Process -Id {}).PrivateMemorySize64 / 1KB",
            std::process::id()
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &ask])
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
    } else {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                let line = s.lines().find(|l| l.starts_with("RssAnon:"))?;
                line.split_whitespace().nth(1)?.parse::<u64>().ok()
            })
    };
    kb.unwrap_or(0) / 1024
}

/// The processor time this process' first thread has used, in hundredths of a second
/// (Linux only).
pub fn main_thread_ticks() -> Option<u64> {
    let own = format!("/proc/self/task/{}/stat", std::process::id());
    let stat = std::fs::read_to_string(own).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some(user + system)
}
