//! A `livekit-server` for the voice scenarios, and printing the logs of
//! the servers a test ran.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::Child;
use tokio::time::Instant;

use super::{LIVEKIT_BIN_ENV, LIVEKIT_KEY, LIVEKIT_SECRET, free_port, fresh_dir, spawn_logged};

/// A `livekit-server` of this test only, on its own loopback ports. No
/// client joins its rooms (the engine is `FakeVoiceEngine`), so it opens no
/// media ports; OwnCord checks its health and issues tokens for it.
pub struct LiveKit {
    child: Child,
    dir: PathBuf,
    pub(super) port: u16,
    log: Arc<Mutex<Vec<String>>>,
}

impl Drop for LiveKit {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if show_logs() {
            dump("livekit", &self.log);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl LiveKit {
    pub(super) async fn start() -> Self {
        let bin = std::env::var(LIVEKIT_BIN_ENV).unwrap_or_else(|_| {
            panic!("{LIVEKIT_BIN_ENV} is not set: run scripts/realserver.sh test")
        });
        let dir = fresh_dir("livekit");
        let (port, tcp) = (free_port(), free_port());
        // Media ports are only bound when a participant joins, which never
        // happens here; spread the ranges anyway.
        let udp = 40_000 + (port % 200) * 50;
        let config = format!(
            r#"port: {port}
bind_addresses: ["127.0.0.1"]
rtc:
  tcp_port: {tcp}
  port_range_start: {udp}
  port_range_end: {}
  use_external_ip: false
  node_ip: 127.0.0.1
keys:
  {LIVEKIT_KEY}: {LIVEKIT_SECRET}
"#,
            udp + 49
        );
        std::fs::write(dir.join("livekit.yaml"), config).unwrap();
        let (child, log) = spawn_logged(&bin, &["--config", "livekit.yaml"], &dir);
        let mut lk = Self {
            child,
            dir,
            port,
            log,
        };
        let end = Instant::now() + Duration::from_secs(30);
        while !lk
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("starting LiveKit server"))
        {
            if let Ok(Some(status)) = lk.child.try_wait() {
                panic!("livekit-server exited at start: {status}");
            }
            assert!(Instant::now() < end, "livekit-server did not start in 30 s");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        lk
    }
}

/// Logs are printed when a test fails, or always with
/// `OWNCORD_REALSERVER_LOGS=1`.
pub(super) fn show_logs() -> bool {
    std::thread::panicking() || std::env::var_os("OWNCORD_REALSERVER_LOGS").is_some()
}

pub(super) fn dump(what: &str, log: &Mutex<Vec<String>>) {
    let log = log.lock().unwrap();
    let skip = log.len().saturating_sub(400);
    eprintln!("---- {what} log (last {} lines) ----", log.len() - skip);
    for line in &log[skip..] {
        eprintln!("{line}");
    }
}
