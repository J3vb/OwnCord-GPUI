//! What a failed request writes into the log. Alone in its binary: the other
//! tests' threads would decide which lines are written (G-904).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::{Arc, Mutex};

use owncord_transport::{AddrPolicy, PinStore, ServerAddr, Transport, TransportOptions};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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

/// Sends one request to a server that answers it with `reply`.
async fn asked_with(reply: &'static str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let server = async {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let _ = tcp.read(&mut [0; 4096]).await.unwrap();
        tcp.write_all(reply.as_bytes()).await.unwrap();
    };
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let addr = ServerAddr::parse(&addr, policy).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    let token = SecretString::from("sentinel-token");
    let path = "/api/v1/dms/424242/members/515151?q=sentinel";
    let _ = tokio::join!(server, transport.delete(path, Some(&token), None));
}

/// A refusal is below what a release writes, trouble is a warning, and
/// neither says with whom or what the request was about.
#[tokio::test]
async fn a_failed_request_is_one_line_with_its_route_and_no_ids() {
    let log = Log::default();
    let to = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter("owncord_transport=debug")
        .with_writer(move || to.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    asked_with("HTTP/1.1 204 No Content\r\n\r\n").await;
    asked_with(concat!(
        "HTTP/1.1 404 Not Found\r\nContent-Length: 47\r\n\r\n",
        r#"{"error":"NOT_FOUND","message":"sentinel text"}"#
    ))
    .await;
    asked_with("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n").await;
    asked_with("").await;

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    let [refused, down, cut] = lines[..] else {
        panic!("{log}");
    };
    assert!(refused.contains("DEBUG") && refused.contains("status=404"));
    assert!(refused.contains("NotFound"), "{refused}");
    assert!(down.contains("WARN") && down.contains("server replied 503"));
    assert!(cut.contains("WARN"), "{cut}");
    for line in lines {
        assert!(line.contains("method=DELETE"), "{line}");
        assert!(line.contains("/api/v1/dms/{id}/members/{id}\""), "{line}");
        assert!(line.contains(" ms="), "{line}");
        for secret in ["424242", "515151", "sentinel"] {
            assert!(!line.contains(secret), "{line}");
        }
    }
}
