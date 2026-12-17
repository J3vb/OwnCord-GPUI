//! LiveKit signalling clients (section 9.3) against a local rustls server:
//! no connection to a host without a pin, the pin read at each connect,
//! binary frames both ways, every HTTP status returned as an answer.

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

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::{SinkExt, StreamExt};
use livekit_net::{Header, HttpMethod, TransportError as LkError};
use owncord_transport::{
    AddrPolicy, LIVEKIT_MAX_HTTP_BODY_BYTES, LiveKitClients, PinSnapshot, PinStore, ServerAddr,
    TransportOptions, fingerprint_hex,
};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone)]
enum Reply {
    /// Echo binary frames; record the request's `authorization` header.
    WsEcho,
    /// Raw HTTP response bytes.
    Http(Vec<u8>),
    /// Complete the upgrade, then read nothing and never answer a close.
    WsSilent,
}

struct Server {
    addr: SocketAddr,
    cert: CertificateDer<'static>,
    /// TCP connections accepted.
    accepted: Arc<AtomicUsize>,
    /// Bytes read after a completed TLS handshake.
    app_bytes: Arc<AtomicUsize>,
    /// The last HTTP request head, lowercased.
    last_request: Arc<std::sync::Mutex<String>>,
}

fn certificate() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    (ck.cert.der().clone(), key)
}

fn http(status: &str, extra: &str, body: &str) -> Reply {
    Reply::Http(
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

async fn start(reply: Reply) -> Server {
    let (cert, key) = certificate();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let app_bytes = Arc::new(AtomicUsize::new(0));
    let last_request = Arc::new(std::sync::Mutex::new(String::new()));
    let (acc, app, last) = (
        Arc::clone(&accepted),
        Arc::clone(&app_bytes),
        Arc::clone(&last_request),
    );
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            acc.fetch_add(1, Ordering::SeqCst);
            let (acceptor, reply, app, last) = (
                acceptor.clone(),
                reply.clone(),
                Arc::clone(&app),
                Arc::clone(&last),
            );
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                match reply {
                    Reply::WsEcho => {
                        let Ok(mut ws) = tokio_tungstenite::accept_async(tls).await else {
                            return;
                        };
                        while let Some(Ok(msg)) = ws.next().await {
                            if let Message::Binary(b) = msg {
                                app.fetch_add(b.len(), Ordering::SeqCst);
                                let _ = ws.send(Message::Binary(b)).await;
                            }
                        }
                    }
                    Reply::WsSilent => {
                        let Ok(ws) = tokio_tungstenite::accept_async(tls).await else {
                            return;
                        };
                        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                        drop(ws);
                    }
                    Reply::Http(bytes) => {
                        let mut buf = [0u8; 4096];
                        let n = tls.read(&mut buf).await.unwrap_or(0);
                        app.fetch_add(n, Ordering::SeqCst);
                        *last.lock().unwrap() =
                            String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                        let _ = tls.write_all(&bytes).await;
                        let _ = tls.shutdown().await;
                    }
                }
            });
        }
    });
    Server {
        addr,
        cert,
        accepted,
        app_bytes,
        last_request,
    }
}

fn clients(pins: &Arc<PinStore>) -> LiveKitClients {
    LiveKitClients::new(
        Arc::clone(pins),
        TransportOptions::default(),
        AddrPolicy::default(),
    )
}

/// Pins `fingerprint` for the server's host key, as a confirmed prompt does.
fn pin(server: &Server, fingerprint: String) -> Arc<PinStore> {
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    let mut snapshot = PinSnapshot::default();
    snapshot
        .certs
        .insert(addr.key().as_str().to_owned(), fingerprint);
    Arc::new(PinStore::from_snapshot(snapshot, None).unwrap())
}

fn token() -> Vec<Header> {
    vec![Header {
        name: "Authorization".to_owned(),
        value: "Bearer canary-token-41c2".to_owned(),
    }]
}

#[tokio::test]
async fn a_host_without_a_pin_is_never_dialled() {
    let server = start(Reply::WsEcho).await;
    let pins = Arc::new(PinStore::new(None));
    let c = clients(&pins);
    let url = format!("wss://{}/livekit/rtc?access_token=canary", server.addr);
    let err = c
        .ws_client()
        .connect(url.clone(), token(), 5_000)
        .await
        .err()
        .unwrap();
    assert!(matches!(err, LkError::Connection(_)));
    assert!(!err.to_string().contains("canary"));
    let http_url = format!("https://{}/livekit/rtc/validate", server.addr);
    assert!(
        c.http_client()
            .request(HttpMethod::Get, http_url, token(), None)
            .await
            .is_err()
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(server.accepted.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_pin_is_read_at_each_connect() {
    let server = start(Reply::WsEcho).await;
    let pins = pin(&server, fingerprint_hex(server.cert.as_ref()));
    let c = clients(&pins);
    let url = format!("wss://{}/livekit/rtc?access_token=t", server.addr);

    let conn = c
        .ws_client()
        .connect(url.clone(), token(), 5_000)
        .await
        .unwrap()
        .connection;
    conn.send(vec![1, 2, 3]).await.unwrap();
    assert_eq!(conn.recv().await.unwrap(), Some(vec![1, 2, 3]));
    conn.close().await;

    // The open client serves every later connect: a forgotten pin refuses
    // the next one before it dials.
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    pins.forget(addr.key());
    let before = server.accepted.load(Ordering::SeqCst);
    assert!(c.ws_client().connect(url, token(), 5_000).await.is_err());
    assert_eq!(server.accepted.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn a_changed_certificate_fails_the_handshake_before_any_byte() {
    let server = start(Reply::WsEcho).await;
    let pins = pin(&server, fingerprint_hex(b"another certificate"));
    let c = clients(&pins);
    let url = format!("wss://{}/livekit/rtc?access_token=t", server.addr);
    let err = c
        .ws_client()
        .connect(url, token(), 5_000)
        .await
        .err()
        .unwrap();
    assert!(matches!(err, LkError::Connection(_)));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);
    // The prompt is the server connection's to raise; the pin is unchanged.
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    assert_eq!(
        pins.pin(addr.key()),
        Some(fingerprint_hex(b"another certificate"))
    );
}

async fn http_reply(reply: Reply) -> Result<livekit_net::HttpResponse, LkError> {
    http_exchange(reply, token()).await.0
}

async fn http_exchange(
    reply: Reply,
    headers: Vec<Header>,
) -> (Result<livekit_net::HttpResponse, LkError>, String) {
    let server = start(reply).await;
    let pins = pin(&server, fingerprint_hex(server.cert.as_ref()));
    let url = format!("https://{}/livekit/rtc/validate", server.addr);
    let result = clients(&pins)
        .http_client()
        .request(HttpMethod::Get, url, headers, None)
        .await;
    let request = server.last_request.lock().unwrap().clone();
    (result, request)
}

#[tokio::test]
async fn the_request_carries_the_token_but_asks_for_no_compression() {
    let mut headers = token();
    headers.push(Header {
        name: "Accept-Encoding".to_owned(),
        value: "gzip".to_owned(),
    });
    let (reply, request) = http_exchange(http("200 OK", "", "{}"), headers).await;
    assert_eq!(reply.unwrap().status, 200);
    assert!(
        request.contains("authorization: bearer canary-token-41c2"),
        "{request}"
    );
    assert!(!request.contains("gzip"), "{request}");
}

#[tokio::test]
async fn close_ends_a_pending_recv_and_later_sends_fail() {
    let server = start(Reply::WsSilent).await;
    let pins = pin(&server, fingerprint_hex(server.cert.as_ref()));
    let url = format!("wss://{}/livekit/rtc?access_token=t", server.addr);
    let conn = clients(&pins)
        .ws_client()
        .connect(url, token(), 5_000)
        .await
        .unwrap()
        .connection;
    let reader = Arc::clone(&conn);
    let pending = tokio::spawn(async move { reader.recv().await });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    conn.close().await;
    let ended = tokio::time::timeout(std::time::Duration::from_secs(2), pending)
        .await
        .expect("recv ends after close")
        .unwrap();
    assert!(matches!(ended, Ok(None)));
    assert!(matches!(conn.send(vec![1]).await, Err(LkError::Closed)));
}

#[tokio::test]
async fn every_http_status_is_an_answer_and_redirects_are_not_followed() {
    let refused = http_reply(http("401 Unauthorized", "", "invalid token"))
        .await
        .unwrap();
    assert_eq!(refused.status, 401);
    assert_eq!(refused.body, b"invalid token");

    let moved = http_reply(http(
        "302 Found",
        "Location: https://elsewhere.example.com/\r\n",
        "",
    ))
    .await
    .unwrap();
    assert_eq!(moved.status, 302);
    assert!(
        moved
            .headers
            .iter()
            .any(|h| h.name == "location" && h.value == "https://elsewhere.example.com/")
    );
}

#[tokio::test]
async fn an_oversize_http_body_is_refused_with_its_headers() {
    let big = "x".repeat(usize::try_from(LIVEKIT_MAX_HTTP_BODY_BYTES).unwrap() + 1);
    let err = http_reply(http("200 OK", "Retry-After: 3\r\n", &big))
        .await
        .err()
        .unwrap();
    let LkError::ResponseTooLarge { headers } = err else {
        panic!("expected ResponseTooLarge, got {err:?}");
    };
    assert!(headers.iter().any(|h| h.name == "retry-after"));
}
