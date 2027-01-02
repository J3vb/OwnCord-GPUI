//! Banning over a local HTTP server that takes its time.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;
use std::time::Duration;

use owncord_client::member_actions::{Ban, MemberApi, Purge};
use owncord_client::moderation::{Moderation, ModerationError};
use owncord_proto::UserId;
use owncord_transport::{AddrPolicy, PinStore, RestCalls, ServerAddr, Transport, TransportOptions};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// How long a usual call may take here, and how long this server takes.
const LIMIT: Duration = Duration::from_millis(300);
const SLOW: Duration = Duration::from_millis(900);

/// Bans everybody, after [`SLOW`].
async fn slow_server() -> Moderation {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                tokio::time::sleep(SLOW).await;
                let body = r#"{"id":7,"purge":{"deleted":40,"complete":true}}"#;
                let length = body.len();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let addr = ServerAddr::parse(&format!("http://127.0.0.1:{port}"), policy).unwrap();
    let options = TransportOptions {
        request_timeout: LIMIT,
        ..TransportOptions::default()
    };
    let transport = Transport::new(addr, Arc::new(PinStore::new(None)), options).unwrap();
    let token = SecretString::from("token-1".to_owned());
    Moderation::new(RestCalls::new(Arc::new(transport), token))
}

/// The server answers a ban that deletes messages once they are gone, which
/// takes longer than a usual call may.
#[tokio::test]
async fn a_ban_that_deletes_messages_waits_for_the_deletion() {
    let api = slow_server().await;
    let ban = |delete_seconds| {
        let ban = Ban {
            reason: "spam".into(),
            hours: None,
            delete_seconds,
        };
        api.ban(UserId::new(7).unwrap(), ban)
    };
    let gone = Purge {
        deleted: 40,
        complete: true,
    };
    assert_eq!(ban(3600).await.unwrap(), Some(gone));
    assert!(matches!(ban(0).await, Err(ModerationError::Unconfirmed)));
}
