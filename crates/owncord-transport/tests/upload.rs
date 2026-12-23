//! Uploads against a loopback server (NET-2 developer mode): the request on
//! the wire, refusals before the body is through, stalls, dropped
//! connections and files that change while they are sent.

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

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use owncord_transport::{
    AddrPolicy, PicturePlace, PinStore, ServerAddr, Transport, TransportOptions, UploadBody,
    UploadError, VoiceNote,
};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const REPLY: &str = r#"{"id":"u-1","filename":"a.png","size":3,"mime":"image/png","width":2,"height":1,"url":"/api/v1/files/u-1"}"#;

/// Larger than the socket buffers hold.
const BIG: usize = 24 * 1024 * 1024;

/// What the server does once it has read the head.
#[derive(Clone, Copy)]
enum Then {
    /// Reads the whole body, then answers.
    Answer(&'static str, &'static str),
    /// Reads the whole body, then answers after a while.
    Late(Duration, &'static str, &'static str),
    /// Answers without reading on.
    Refuse(&'static str, &'static str),
    /// Drops the connection.
    Drop,
    /// Reads nothing more and says nothing.
    Stall,
    /// Reads everything and says nothing.
    Mute,
}

fn head_end(b: &[u8]) -> Option<usize> {
    b.windows(4).position(|w| w == b"\r\n\r\n").map(|n| n + 4)
}

async fn serve_one(mut tcp: TcpStream, then: Then) -> Vec<u8> {
    let mut seen = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    let head = loop {
        let n = tcp.read(&mut chunk).await.unwrap();
        seen.extend_from_slice(&chunk[..n]);
        if let Some(end) = head_end(&seen) {
            break end;
        }
    };
    let text = String::from_utf8_lossy(&seen[..head]).to_ascii_lowercase();
    let length: usize = text
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map_or(0, |v| v.trim().parse().unwrap());
    if matches!(then, Then::Answer(..) | Then::Late(..) | Then::Mute) {
        while seen.len() < head + length {
            let n = tcp.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                return seen;
            }
            seen.extend_from_slice(&chunk[..n]);
        }
    }
    if let Then::Late(wait, ..) = then {
        tokio::time::sleep(wait).await;
    }
    match then {
        Then::Answer(status, body) | Then::Late(_, status, body) | Then::Refuse(status, body) => {
            let out = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nRetry-After: 7\r\n\r\n{body}",
                body.len()
            );
            tcp.write_all(out.as_bytes()).await.unwrap();
            // Kept open, as Go's server lingers: a close with unread bytes
            // resets the connection, and Windows then drops the reply (G-573).
            if matches!(then, Then::Refuse(..)) {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut chunk)).await;
        }
        Then::Drop => {}
        Then::Stall | Then::Mute => tokio::time::sleep(Duration::from_secs(60)).await,
    }
    seen
}

async fn serve(then: Then) -> (Transport, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        serve_one(tcp, then).await
    });
    let addr = ServerAddr::parse(
        &format!("http://127.0.0.1:{port}"),
        AddrPolicy {
            allow_plain_loopback: true,
        },
    )
    .unwrap();
    let options = TransportOptions {
        upload_stall: Duration::from_millis(300),
        ..TransportOptions::default()
    };
    let t = Transport::new(addr, Arc::new(PinStore::new(None)), options).unwrap();
    (t, seen)
}

fn tok() -> SecretString {
    SecretString::from("tok")
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("oc-transport-{name}-{}", std::process::id()))
}

async fn upload(t: &Transport, bytes: Vec<u8>) -> Result<String, UploadError> {
    let body = UploadBody::bytes(Arc::from(bytes));
    let reply = t.upload("a.png", body, &tok(), Arc::default()).await?;
    Ok(reply.id)
}

#[tokio::test]
async fn a_file_goes_out_as_one_part_named_by_its_base_name() {
    let (t, seen) = serve(Then::Answer("201 Created", REPLY)).await;
    let path = temp("whole");
    let bytes: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&path, &bytes).unwrap();
    let body = UploadBody::open(&path).await.unwrap();
    assert_eq!(body.size(), 100_000);
    let sent = Arc::new(AtomicU64::new(0));
    let reply = t
        .upload("/home/me/a.png", body, &tok(), Arc::clone(&sent))
        .await
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!((&*reply.id, reply.width), ("u-1", Some(2)));
    assert_eq!(sent.load(Ordering::Relaxed), 100_000);

    drop(t);
    let seen = seen.await.unwrap();
    let head = head_end(&seen).unwrap();
    let lines = String::from_utf8_lossy(&seen[..head]).to_ascii_lowercase();
    assert!(lines.starts_with("post /api/v1/uploads "));
    assert!(lines.contains("authorization: bearer tok"));
    assert!(lines.contains("content-type: multipart/form-data; boundary="));
    let part = head + head_end(&seen[head..]).unwrap();
    let part_head = String::from_utf8_lossy(&seen[head..part]).to_string();
    assert!(part_head.contains(r#"name="file"; filename="a.png""#));
    assert!(!part_head.contains("home"));
    assert_eq!(&seen[part..part + bytes.len()], &bytes[..]);
}

#[tokio::test]
async fn a_voice_message_says_its_length_and_loudness() {
    let (t, seen) = serve(Then::Answer("201 Created", REPLY)).await;
    let body = UploadBody::bytes(Arc::from(vec![1; 3])).with_voice(VoiceNote {
        duration_ms: 1_500,
        waveform: "_-A".into(),
    });
    t.upload("voice-message.ogg", body, &tok(), Arc::default())
        .await
        .unwrap();
    drop(t);
    let seen = seen.await.unwrap();
    let line = String::from_utf8_lossy(&seen[..head_end(&seen).unwrap()]).to_string();
    let want = "POST /api/v1/uploads?voice_duration_ms=1500&voice_waveform=_-A ";
    assert!(line.starts_with(want), "{line}");
}

#[tokio::test]
async fn a_refusal_keeps_its_type_and_retry_time() {
    let body = r#"{"error":"RATE_LIMITED","message":"slow down"}"#;
    let (t, _seen) = serve(Then::Answer("429 Too Many Requests", body)).await;
    let retry_after = Some(Duration::from_secs(7));
    assert_eq!(
        upload(&t, vec![1; 3]).await,
        Err(UploadError::RateLimited { retry_after })
    );
}

#[tokio::test]
async fn a_refusal_before_the_body_is_through_is_still_read() {
    let body = r#"{"error":"STORAGE_QUOTA_EXCEEDED","message":"full"}"#;
    let (t, _seen) = serve(Then::Refuse("507 Insufficient Storage", body)).await;
    assert_eq!(upload(&t, vec![1; BIG]).await, Err(UploadError::QuotaFull));
}

#[tokio::test]
async fn a_dropped_connection_is_a_network_error() {
    let (t, _seen) = serve(Then::Drop).await;
    assert_eq!(upload(&t, vec![1; BIG]).await, Err(UploadError::Network));
}

#[tokio::test]
async fn a_server_that_stops_reading_or_never_answers_times_out() {
    let (t, _seen) = serve(Then::Stall).await;
    assert_eq!(upload(&t, vec![1; BIG]).await, Err(UploadError::TimedOut));
    let (t, _seen) = serve(Then::Mute).await;
    assert_eq!(upload(&t, vec![1; 3]).await, Err(UploadError::TimedOut));
}

/// The stall limit alone would give up after 1.2 s; 64 KiB that may still be
/// buffered add 4 s.
#[tokio::test]
async fn a_late_reply_is_awaited_while_bytes_may_be_buffered() {
    let late = Then::Late(Duration::from_secs(2), "201 Created", REPLY);
    let (t, _seen) = serve(late).await;
    assert_eq!(upload(&t, vec![1; 64 * 1024]).await.unwrap(), "u-1");
}

#[tokio::test]
async fn a_file_that_cannot_be_read_whole_is_a_file_error() {
    let missing = UploadBody::open(&temp("missing")).await;
    assert_eq!(missing.unwrap_err(), UploadError::File);
    let folder = UploadBody::open(&std::env::temp_dir()).await;
    assert_eq!(folder.unwrap_err(), UploadError::File);

    let (t, _seen) = serve(Then::Answer("201 Created", REPLY)).await;
    let path = temp("shrinks");
    std::fs::write(&path, vec![0; 100_000]).unwrap();
    let body = UploadBody::open(&path).await.unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(10).unwrap();
    let got = t.upload("a", body, &tok(), Arc::default()).await;
    std::fs::remove_file(&path).unwrap();
    assert_eq!(got.unwrap_err(), UploadError::File);
}

#[tokio::test]
async fn a_withdrawal_names_the_upload() {
    let (t, seen) = serve(Then::Answer("204 No Content", "")).await;
    t.withdraw_upload("u-1", &tok()).await.unwrap();
    assert!(t.withdraw_upload("../users/1", &tok()).await.is_err());
    drop(t);
    let seen = String::from_utf8(seen.await.unwrap()).unwrap();
    assert!(seen.starts_with("DELETE /api/v1/uploads/u-1 "));
    assert!(
        seen.to_ascii_lowercase()
            .contains("authorization: bearer tok")
    );
}

#[tokio::test]
async fn a_picture_goes_to_its_place_and_is_removed_there() {
    let places = [
        (PicturePlace::Avatar, "/api/v1/users/me/avatar"),
        (PicturePlace::Banner, "/api/v1/users/me/banner"),
        (PicturePlace::GroupIcon(7), "/api/v1/dms/7/icon"),
    ];
    for (place, path) in places {
        let (t, seen) = serve(Then::Answer("204 No Content", "")).await;
        let body = UploadBody::bytes(Arc::from(vec![9; 5]));
        t.set_picture(place, body, &tok()).await.unwrap();
        drop(t);
        let seen = seen.await.unwrap();
        assert!(seen.starts_with(format!("POST {path} ").as_bytes()));
        assert!(seen.windows(5).any(|w| w == [9; 5]));

        let (t, seen) = serve(Then::Answer("204 No Content", "")).await;
        t.remove_picture(place, &tok()).await.unwrap();
        drop(t);
        let seen = String::from_utf8(seen.await.unwrap()).unwrap();
        assert!(seen.starts_with(&format!("DELETE {path} ")));
        assert!(
            seen.to_ascii_lowercase()
                .contains("authorization: bearer tok")
        );
    }
}

#[tokio::test]
async fn a_server_without_storage_refuses_a_picture_by_status() {
    let (t, _seen) = serve(Then::Answer("405 Method Not Allowed", "")).await;
    let body = UploadBody::bytes(Arc::from(vec![9; 5]));
    assert_eq!(
        t.set_picture(PicturePlace::Avatar, body, &tok()).await,
        Err(UploadError::Refused(405))
    );
    let (t, _seen) = serve(Then::Answer("404 Not Found", "")).await;
    assert_eq!(
        t.remove_picture(PicturePlace::Banner, &tok()).await,
        Err(UploadError::Refused(404))
    );
}
