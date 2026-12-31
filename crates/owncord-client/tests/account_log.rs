//! What the answer to a change of the account writes into the log. Alone in
//! its binary: the other tests' threads would decide which lines are written
//! (G-904).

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

use owncord_client::account::BoxFuture;
use owncord_client::{Account, AccountApi, AccountHooks};
use owncord_transport::{AddrPolicy, PinStore, RestCalls, ServerAddr, Transport, TransportOptions};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Where a subscriber writes, for the test to read.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct NoHooks;

impl AccountHooks for NoHooks {
    fn password_changed(&self, _: &SecretString) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn username_changed(&self, _: &str) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn signed_out(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn deleted(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// An account on a server that answers each request with the next of
/// `bodies`.
async fn account(bodies: Vec<&'static str>) -> Account {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        for body in bodies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut got = String::new();
            let mut buf = [0u8; 2048];
            // The request's own body ends it.
            while !got.ends_with('}') {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "the client closed early");
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            let length = body.len();
            let reply = format!(
                "HTTP/1.1 200 X\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let addr = ServerAddr::parse(&format!("http://127.0.0.1:{port}"), policy).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    let calls = RestCalls::new(Arc::new(transport), SecretString::from("token-1"));
    Account::new(calls, Arc::new(NoHooks))
}

/// The usual answer is empty and no line; one that can't be read is one, and
/// the change is made all the same.
#[tokio::test]
async fn an_empty_answer_to_a_change_is_no_warning() {
    let log = Log::default();
    let to = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || to.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let account = account(vec!["", "<html>"]).await;
    let change = || {
        let new = SecretString::from("new");
        account.change_password(SecretString::from("old"), new, false)
    };
    assert!(!change().await.unwrap().others_stay);
    assert_eq!(log.text(), "");
    assert!(!change().await.unwrap().others_stay);
    assert_eq!(log.text().lines().count(), 1, "{}", log.text());
}
