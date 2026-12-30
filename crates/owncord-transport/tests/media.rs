//! Media fetches against a loopback server (NET-2): the
//! label extension, the canonical retry behind a proxy that answers
//! extension paths itself, bearer scope and caps.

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

use std::sync::{Arc, Mutex};

use owncord_transport::{
    AddrPolicy, MediaKind, MediaPart, PinStore, ServerAddr, Transport, TransportError,
    TransportOptions,
};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One request the server saw: its path and whether it carried a bearer.
type Seen = Arc<Mutex<Vec<(String, bool)>>>;

/// Serves `route(path) -> (status line, extra headers, body)`.
async fn serve(route: fn(&str) -> (&'static str, &'static str, Vec<u8>)) -> (Transport, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = tcp.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let bearer = head
                    .to_ascii_lowercase()
                    .contains("authorization: bearer tok");
                let range = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: "))
                    .map(|r| format!(" {r}"))
                    .unwrap_or_default();
                log.lock().unwrap().push((format!("{path}{range}"), bearer));
                let (status, headers, body) = route(&path);
                let mut out = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(&body);
                let _ = tcp.write_all(&out).await;
                let _ = tcp.shutdown().await;
            });
        }
    });
    let addr = ServerAddr::parse(
        &format!("http://127.0.0.1:{port}"),
        AddrPolicy {
            allow_plain_loopback: true,
        },
    )
    .unwrap();
    let t = Transport::new(
        addr,
        Arc::new(PinStore::new(None)),
        TransportOptions::default(),
    )
    .unwrap();
    (t, seen)
}

fn token() -> SecretString {
    SecretString::from("tok".to_owned())
}

const PNG: &str = "Content-Type: image/png\r\n";
const SERVER_PNG: &str = "Content-Type: image/png\r\nVary: *\r\n";

#[tokio::test]
async fn automatic_loads_ask_for_the_labelled_path_with_the_bearer() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/f1/thumb.webp?size=128" => ("200 OK", SERVER_PNG, b"img".to_vec()),
        "/api/v1/files/f1" => ("200 OK", PNG, b"full".to_vec()),
        _ => ("404 Not Found", "Vary: *\r\n", Vec::new()),
    })
    .await;
    let r = t
        .get_media(
            "/api/v1/files/f1/thumb?size=128",
            Some(&token()),
            Some(MediaKind::Image),
            1024,
        )
        .await
        .unwrap();
    assert_eq!(r.bytes, b"img");
    assert_eq!(r.content_type.as_deref(), Some("image/png"));
    let r = t
        .get_media("/api/v1/files/f1", Some(&token()), None, 1024)
        .await
        .unwrap();
    assert_eq!(
        r.bytes, b"full",
        "a download the user asked for is canonical"
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            ("/api/v1/files/f1/thumb.webp?size=128".to_owned(), true),
            ("/api/v1/files/f1".to_owned(), true),
        ]
    );
}

/// The server marks the still of a moving picture with a header.
#[tokio::test]
async fn a_still_says_whether_its_original_moves() {
    let (t, _) = serve(|p| match p {
        "/api/v1/files/f1/thumb.webp?size=128" => (
            "200 OK",
            "Content-Type: image/png\r\nX-Image-Animated: 1\r\nVary: *\r\n",
            b"img".to_vec(),
        ),
        _ => ("200 OK", SERVER_PNG, b"img".to_vec()),
    })
    .await;
    for (id, moves) in [("f1", true), ("f2", false)] {
        let path = format!("/api/v1/files/{id}/thumb?size=128");
        let kind = Some(MediaKind::Image);
        let r = t.get_media(&path, Some(&token()), kind, 1024).await;
        assert_eq!(r.unwrap().animated, moves, "{id}");
    }
}

/// Edge case 1: a proxy in front of the server answers extension paths with
/// its own 404; the canonical path is asked once and later loads skip the
/// extension.
#[tokio::test]
async fn a_proxy_404_falls_back_to_canonical_and_stops_labelling() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/link-previews/images/aa" | "/api/v1/link-previews/images/bb" => {
            ("200 OK", PNG, b"thumb".to_vec())
        }
        _ => (
            "404 Not Found",
            "Content-Type: text/html\r\n",
            b"<h1>nope</h1>".to_vec(),
        ),
    })
    .await;
    let kind = Some(MediaKind::Image);
    let r = t
        .get_media(
            "/api/v1/link-previews/images/aa",
            Some(&token()),
            kind,
            1024,
        )
        .await
        .unwrap();
    assert_eq!(r.bytes, b"thumb");
    let clone = t.clone();
    let r = clone
        .get_media(
            "/api/v1/link-previews/images/bb",
            Some(&token()),
            kind,
            1024,
        )
        .await
        .unwrap();
    assert_eq!(r.bytes, b"thumb");
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(
        paths,
        [
            "/api/v1/link-previews/images/aa.webp",
            "/api/v1/link-previews/images/aa",
            "/api/v1/link-previews/images/bb",
        ]
    );
}

/// Edge case 2: the server itself says the file is gone (its 404 carries
/// `Vary: *`): no retry, and labelling goes on.
#[tokio::test]
async fn a_server_404_is_final_and_keeps_labelling() {
    let (t, seen) = serve(|_| ("404 Not Found", "Vary: *\r\n", Vec::new())).await;
    let kind = Some(MediaKind::Image);
    for _ in 0..2 {
        let err = t
            .get_media("/api/v1/emoji/7/image", Some(&token()), kind, 1024)
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Http { status: 404, .. }));
    }
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(
        paths,
        ["/api/v1/emoji/7/image.webp", "/api/v1/emoji/7/image.webp"]
    );
}

#[tokio::test]
async fn other_routes_and_foreign_urls_are_refused_before_any_request() {
    let (t, seen) = serve(|_| ("200 OK", PNG, b"x".to_vec())).await;
    for path in [
        "/api/v1/users/me",
        "https://evil.example/api/v1/files/x",
        "//evil.example/api/v1/files/x",
        "/api/v1/files/../users/me",
        "/api/v1/files/%2e%2e/users/me",
        "/api/v1/files/./x",
        "/api/v1/files/x%2f..%2f..%2fusers%2fme",
    ] {
        let err = t
            .get_media(path, Some(&token()), None, 1024)
            .await
            .unwrap_err();
        assert!(
            matches!(err, TransportError::ForeignOrigin),
            "{path}: {err:?}"
        );
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn bodies_over_the_cap_are_refused() {
    let (t, _) = serve(|_| ("200 OK", SERVER_PNG, vec![0u8; 4096])).await;
    let err = t
        .get_media(
            "/api/v1/files/big",
            Some(&token()),
            Some(MediaKind::Image),
            1024,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::BodyTooLarge { cap: 1024 }));
}

#[tokio::test]
async fn a_download_reads_the_canonical_path_in_pieces() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/f1" => ("200 OK", PNG, vec![7u8; 100_000]),
        _ => ("404 Not Found", "Vary: *\r\n", Vec::new()),
    })
    .await;
    let mut d = t
        .download_media("/api/v1/files/f1", Some(&token()), 100_000)
        .await
        .unwrap();
    assert_eq!(d.length(), Some(100_000));
    let mut body = Vec::new();
    while let Some(piece) = d.chunk().await.unwrap() {
        body.extend_from_slice(&piece);
    }
    assert_eq!(body, vec![7u8; 100_000]);
    assert_eq!(
        seen.lock().unwrap().clone(),
        [("/api/v1/files/f1".to_owned(), true)]
    );
}

#[tokio::test]
async fn the_start_of_a_file_is_asked_for_and_read_no_further() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/log" => ("200 OK", PNG, vec![7u8; 100_000]),
        "/api/v1/files/short" => ("206 Partial Content", PNG, vec![8u8; 5]),
        _ => ("404 Not Found", "Vary: *\r\n", Vec::new()),
    })
    .await;
    let head = t
        .get_media_head("/api/v1/files/log", Some(&token()), 65_536)
        .await
        .unwrap();
    assert_eq!(head, vec![7u8; 65_536]);
    let head = t
        .get_media_head("/api/v1/files/short", Some(&token()), 65_536)
        .await
        .unwrap();
    assert_eq!(head, vec![8u8; 5]);
    assert_eq!(
        seen.lock().unwrap().first().cloned(),
        Some(("/api/v1/files/log bytes=0-65535".to_owned(), true))
    );
    let err = t
        .get_media_head("/api/v1/users/me", Some(&token()), 16)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::ForeignOrigin), "{err:?}");
}

#[tokio::test]
async fn a_download_is_refused_off_the_media_routes_or_over_the_cap() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/big" => ("200 OK", PNG, vec![0u8; 4096]),
        _ => ("404 Not Found", "Vary: *\r\n", Vec::new()),
    })
    .await;
    let err = t
        .download_media("/api/v1/users/me", Some(&token()), 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::ForeignOrigin), "{err:?}");
    assert!(seen.lock().unwrap().is_empty());
    let err = t
        .download_media("/api/v1/files/big", Some(&token()), 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::BodyTooLarge { cap: 1024 }));
    let err = t
        .download_media("/api/v1/files/gone", Some(&token()), 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::Http { status: 404, .. }));
}

/// A login or block page of a proxy is not the file; a `.html` someone
/// uploaded is one, and the server names it.
#[tokio::test]
async fn a_web_page_is_no_media_unless_it_is_the_stored_file() {
    const PAGE: &str = "Content-Type: text/html; charset=utf-8\r\n";
    let (t, _) = serve(|p| match p {
        "/api/v1/files/mine" => (
            "200 OK",
            "Content-Type: text/html\r\nContent-Disposition: attachment; filename=a.html\r\n",
            b"<p>".to_vec(),
        ),
        _ => ("200 OK", PAGE, b"<html>".to_vec()),
    })
    .await;
    let err = t
        .download_media("/api/v1/files/f1", Some(&token()), 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::WebPage { .. }), "{err:?}");
    let err = t
        .get_media("/api/v1/files/f1", Some(&token()), None, 1024)
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::WebPage { .. }), "{err:?}");
    let mut d = t
        .download_media("/api/v1/files/mine", Some(&token()), 1024)
        .await
        .unwrap();
    assert_eq!(d.chunk().await.unwrap(), Some(b"<p>".to_vec()));
}

/// `Content-Range` as a file of 1,000 bytes gives it.
const PART: &str = "Content-Type: video/mp4\r\nVary: *\r\nContent-Range: bytes 100-199/1000\r\n";

#[tokio::test]
async fn a_part_of_a_video_says_where_it_goes() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/f1.mp4" => ("206 Partial Content", PART, vec![7; 100]),
        _ => ("404 Not Found", "Vary: *\r\n", Vec::new()),
    })
    .await;
    let part = part(&t, 100..200, 0).await.unwrap();
    assert_eq!((part.start, part.total), (100, 1000));
    assert_eq!(part.bytes, [7; 100]);
    let paths = seen.lock().unwrap().clone();
    assert_eq!(
        paths,
        [("/api/v1/files/f1.mp4 bytes=100-199".to_owned(), true)]
    );
}

async fn part(
    t: &Transport,
    range: std::ops::Range<u64>,
    whole: u64,
) -> Result<MediaPart, TransportError> {
    let kind = Some(MediaKind::Video);
    t.get_media_part("/api/v1/files/f1", Some(&token()), kind, range, whole)
        .await
}

/// What stands in front of the server may send the file whole: taken when it
/// is small enough.
#[tokio::test]
async fn a_whole_file_in_place_of_a_part_is_taken_up_to_a_size() {
    let (t, _) = serve(|_| ("200 OK", "Content-Type: video/mp4\r\n", vec![7; 1000])).await;
    let got = part(&t, 100..200, 1000).await.unwrap();
    assert_eq!((got.start, got.total, got.bytes.len()), (0, 1000, 1000));
    let error = part(&t, 100..200, 999).await.unwrap_err();
    assert!(matches!(error, TransportError::BodyTooLarge { cap: 999 }));
}

/// Another part than the one asked for, or more of it, is refused.
#[tokio::test]
async fn a_part_that_was_not_asked_for_is_refused() {
    let (t, _) = serve(|_| ("206 Partial Content", PART, vec![7; 100])).await;
    assert!(part(&t, 0..100, 1000).await.is_err(), "it starts elsewhere");
    let error = part(&t, 100..150, 1000).await.unwrap_err();
    assert!(matches!(error, TransportError::BodyTooLarge { cap: 50 }));
}

/// Edge case: less of a part than there is. At the end of the file there is
/// less than was asked for.
#[tokio::test]
async fn a_part_comes_whole_or_not() {
    let (t, _) = serve(|_| ("206 Partial Content", PART, vec![7; 99])).await;
    assert!(part(&t, 100..200, 1000).await.is_err());
    const END: &str = "Content-Type: video/mp4\r\nContent-Range: bytes 100-198/199\r\n";
    let (t, _) = serve(|_| ("206 Partial Content", END, vec![7; 99])).await;
    let got = part(&t, 100..200, 1000).await.unwrap();
    assert_eq!((got.start, got.total, got.bytes.len()), (100, 199, 99));
}

/// A proxy that refuses the extension is asked without it, once.
#[tokio::test]
async fn a_part_is_asked_for_without_the_extension_when_that_is_refused() {
    let (t, seen) = serve(|p| match p {
        "/api/v1/files/f1" => ("206 Partial Content", PART, vec![7; 100]),
        _ => ("404 Not Found", "", Vec::new()),
    })
    .await;
    for _ in 0..2 {
        part(&t, 100..200, 0).await.unwrap();
    }
    let paths: Vec<_> = seen.lock().unwrap().iter().map(|s| s.0.clone()).collect();
    assert_eq!(
        paths,
        [
            "/api/v1/files/f1.mp4 bytes=100-199",
            "/api/v1/files/f1 bytes=100-199",
            "/api/v1/files/f1 bytes=100-199"
        ]
    );
}
