//! A lost connection says why: in the log and to the app. Alone in its
//! binary, because the log of a test is only whole there (G-904).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::DropCause;
use owncord_testserver::FakeServer;

use common::Harness;
use common::device::Device;

/// Where a subscriber writes, for the test to read.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The lines about lost connections.
    fn lost(&self) -> Vec<String> {
        let log = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        let lines = log.lines().filter(|l| l.contains("connection was lost"));
        lines.map(str::to_owned).collect()
    }
}

/// What ends the connection.
type End = fn(&FakeServer);

#[tokio::test(start_paused = true)]
async fn each_lost_connection_is_one_line_with_its_own_cause() {
    let log = Log::default();
    let to = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter("owncord_core=info")
        .with_writer(move || to.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let server = FakeServer::new();
    server.add_account("sentinel-token", 7, "sentinel");
    let mut device = Harness::start(&server, "sentinel-token", 7);
    device.connected().await;
    assert_eq!(device.handle.counters().last_drop(), None);

    let code = Some(1012);
    let ends: [(End, DropCause); 4] = [
        (|s| s.close_all(1012), DropCause::Closed { code }),
        (FakeServer::cut_all, DropCause::Closed { code: None }),
        (FakeServer::freeze_all, DropCause::Silent),
        (|s| s.inject_wrong("sentinel {"), DropCause::Unreadable),
    ];
    for (i, (end, cause)) in ends.into_iter().enumerate() {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let signed_in = server.auth_count();
        end(&server);
        let again = |d: &mut Harness| server.auth_count() > signed_in && d.is_connected();
        device.until("the next connection", again).await;
        assert_eq!(device.handle.counters().last_drop(), Some(cause));
        let lines = log.lost();
        assert_eq!(lines.len(), i + 1, "{lines:?}");
        let line = &lines[i];
        assert!(line.contains("INFO"), "{line}");
        assert!(line.contains(&format!("cause={cause:?}")), "{line}");
        assert!(line.contains(" connected_s="), "{line}");
        assert!(!line.contains("sentinel"), "{line}");
    }
    device.finish().await;
    assert_eq!(log.lost().len(), ends.len(), "a goodbye loses nothing");
}
