//! A `livekit-server` for the voice scenarios, and printing the logs of
//! the servers a test ran.

use std::path::PathBuf;
use std::sync::Mutex;

use super::{
    LIVEKIT_BIN_ENV, LIVEKIT_KEY, LIVEKIT_SECRET, Logged, NEW_PORTS, Server, free_port, fresh_dir,
    spawn_logged,
};

/// A `livekit-server` of this test only, on its own loopback ports. No
/// client joins its rooms (the engine is `FakeVoiceEngine`), so it opens no
/// media ports; OwnCord checks its health and issues tokens for it.
pub struct LiveKit {
    process: Logged,
    dir: PathBuf,
    /// The HTTP port on 127.0.0.1.
    pub port: u16,
}

impl Drop for LiveKit {
    fn drop(&mut self) {
        self.process.stop("livekit");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl LiveKit {
    pub(super) async fn start() -> Self {
        Self::start_on(free_port()).await
    }

    /// Starts it on `port`, or on another when that is taken.
    pub async fn start_on(port: u16) -> Self {
        let mut livekit = Self::spawn(port);
        for _ in 0..NEW_PORTS {
            if livekit.runs().await {
                return livekit;
            }
            livekit = Self::spawn(free_port());
        }
        assert!(livekit.runs().await, "every port of livekit was taken");
        livekit
    }

    async fn runs(&mut self) -> bool {
        let started = |l: &String| l.contains("starting LiveKit server");
        self.process
            .runs("livekit-server", |log| log.iter().any(started))
            .await
    }

    fn spawn(port: u16) -> Self {
        let bin = std::env::var(LIVEKIT_BIN_ENV).unwrap_or_else(|_| {
            panic!("{LIVEKIT_BIN_ENV} is not set: run scripts/realserver.sh test")
        });
        let dir = fresh_dir("livekit");
        let tcp = free_port();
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
        Self {
            process: spawn_logged(&bin, &["--config", "livekit.yaml"], &dir),
            dir,
            port,
        }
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

/// A program whose port something else took is started
/// again on another one (G-901).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_taken_port_is_changed() {
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = other.local_addr().unwrap().port();
    let livekit = LiveKit::start_on(taken).await;
    assert_ne!(livekit.port, taken);
    let server = Server::start_on(taken, Some(livekit)).await;
    assert_ne!(server.port, taken);
    server.transport(server.port).await;
}
