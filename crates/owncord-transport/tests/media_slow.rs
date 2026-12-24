//! How long a media file may take: as long as it needs while pieces of it
//! arrive, and no longer than the request timeout between two of them.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;
use std::time::Duration;

use owncord_transport::{
    AddrPolicy, MediaReply, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TIMEOUT: Duration = Duration::from_millis(1_000);
const PIECE: [u8; 1_000] = [7; 1_000];
const PIECES: usize = 8;

/// Loads a file whose pieces come `apart`.
async fn load(apart: Duration) -> Result<MediaReply, TransportError> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let _ = tcp.read(&mut [0u8; 4096]).await;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: audio/mpeg\r\n\r\n",
            PIECE.len() * PIECES
        );
        let _ = tcp.write_all(head.as_bytes()).await;
        for _ in 0..PIECES {
            tokio::time::sleep(apart).await;
            if tcp.write_all(&PIECE).await.is_err() {
                return;
            }
        }
    });
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let options = TransportOptions {
        request_timeout: TIMEOUT,
        ..TransportOptions::default()
    };
    let addr = ServerAddr::parse(&format!("http://127.0.0.1:{port}"), policy).unwrap();
    let t = Transport::new(addr, Arc::new(PinStore::new(None)), options).unwrap();
    t.get_media("/api/v1/files/f1", None, None, 100_000).await
}

#[tokio::test]
async fn a_file_that_keeps_coming_may_take_longer_than_the_timeout() {
    let start = std::time::Instant::now();
    let file = load(TIMEOUT / 5).await.unwrap();
    assert!(start.elapsed() > TIMEOUT);
    assert_eq!(file.bytes, PIECE.repeat(PIECES));
}

#[tokio::test]
async fn a_file_that_stops_coming_fails() {
    let err = load(TIMEOUT * 5).await.unwrap_err();
    assert!(matches!(err, TransportError::Timeout(_)), "{err:?}");
}
