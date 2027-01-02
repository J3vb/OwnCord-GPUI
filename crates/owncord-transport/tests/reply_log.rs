//! What a reply that is of no use writes into the log. Alone in its binary:
//! the other tests' threads would decide which lines are written (G-904).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::sync::{Arc, Mutex};

use owncord_transport::{TransportError, read_optional, read_reply};
use serde::Deserialize;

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

#[derive(Debug, Deserialize)]
struct Named {
    name: String,
}

#[test]
fn a_reply_of_no_use_is_one_line_with_what_it_was_and_not_what_it_held() {
    let log = Log::default();
    let to = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || to.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let good = read_reply::<Named>("a name", br#"{"name":"sentinel"}"#);
    assert_eq!(good.unwrap().name, "sentinel");
    assert!(read_optional::<Named>("a name", b" \n").unwrap().is_none());
    let bodies: [&[u8]; 3] = [
        b"<html>sentinel</html>",
        b"sentinel \xff",
        br#"{"name":["sentinel"]}"#,
    ];
    for body in bodies {
        let e = read_reply::<Named>("a name", body).unwrap_err();
        assert!(matches!(e, TransportError::Decode(_)), "{e}");
    }

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert_eq!(log.lines().count(), bodies.len(), "{log}");
    for line in log.lines() {
        assert!(line.contains("WARN") && line.contains("what=\"a name\""));
        assert!(!line.contains("sentinel"), "{line}");
    }
}
