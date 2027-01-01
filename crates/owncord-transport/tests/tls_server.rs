//! Local TLS server suite (section 7.8): zero bytes before trust, pin match,
//! mismatch, first use, plain http to loopback only, redirects, foreign
//! origins and oversize bodies, against a real rustls server with an rcgen
//! certificate.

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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use owncord_proto::RestErrorCode;
use owncord_proto::payloads::{
    LoginOutcome, LoginRequest, RecoverRequest, RegisterOutcome, RegisterRequest, RegistrationMode,
};
use owncord_transport::{
    AddrPolicy, PinSnapshot, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
    Unreached, WsEvent, fingerprint_hex,
};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Message;

/// What the server does after a completed handshake.
#[derive(Clone)]
enum Reply {
    /// Raw HTTP response bytes.
    Http(Vec<u8>),
    /// A `200` whose body comes one byte at a time, this far apart; one that
    /// names more bytes than it sends falls silent.
    Slow {
        body: &'static str,
        named: usize,
        gap: Duration,
    },
    /// Read the request, then close without an answer.
    Hangup,
    /// Read the request, then send bytes that are no TLS record.
    BadRecord,
    /// Echo WebSocket text frames.
    WsEcho,
    /// Complete the upgrade, then drop the connection without a close frame.
    WsDrop,
}

struct Server {
    addr: SocketAddr,
    cert: CertificateDer<'static>,
    /// Application bytes read from clients that completed a handshake.
    app_bytes: Arc<AtomicUsize>,
    /// Handshakes the client aborted.
    refused: Arc<AtomicUsize>,
    /// The last HTTP request read, head and body.
    last_request: Arc<Mutex<String>>,
    /// The key exchange group of every completed handshake.
    groups: Arc<Mutex<Vec<NamedGroup>>>,
}

fn http(status: &str, extra_headers: &str, body: &str) -> Reply {
    Reply::Http(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn login_ok() -> Reply {
    http("200 OK", "", r#"{"token":"tok-123"}"#)
}

fn certificate() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    (ck.cert.der().clone(), key)
}

async fn read_request<S: AsyncRead + Unpin>(stream: &mut S) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return buf;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let body_len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buf.len() >= end + 4 + body_len {
                return buf;
            }
        }
    }
}

async fn serve_one<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    reply: Reply,
    app: &AtomicUsize,
    last: &Mutex<String>,
) {
    match reply {
        Reply::Http(bytes) => {
            let request = read_request(&mut stream).await;
            app.fetch_add(request.len(), Ordering::SeqCst);
            *last.lock().unwrap() = String::from_utf8_lossy(&request).into_owned();
            let _ = stream.write_all(&bytes).await;
            let _ = stream.shutdown().await;
        }
        Reply::Slow { body, named, gap } => {
            read_request(&mut stream).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {named}\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes()).await;
            for byte in body.as_bytes() {
                tokio::time::sleep(gap).await;
                let _ = stream.write_all(&[*byte]).await;
                let _ = stream.flush().await;
            }
            if named > body.len() {
                std::future::pending::<()>().await;
            }
        }
        Reply::Hangup | Reply::BadRecord => {
            let request = read_request(&mut stream).await;
            app.fetch_add(request.len(), Ordering::SeqCst);
        }
        Reply::WsEcho => {
            let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            while let Some(Ok(msg)) = ws.next().await {
                if let Message::Text(t) = msg {
                    app.fetch_add(t.len(), Ordering::SeqCst);
                    let _ = ws.send(Message::Text(t)).await;
                }
            }
        }
        Reply::WsDrop => {
            let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            drop(ws);
        }
    }
}

async fn start_tls(reply: Reply) -> Server {
    start_tls_with(reply, aws_lc_rs::default_provider()).await
}

async fn start_tls_with(reply: Reply, provider: CryptoProvider) -> Server {
    let (cert, key) = certificate();
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_bytes = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let last_request = Arc::new(Mutex::new(String::new()));
    let groups = Arc::new(Mutex::new(Vec::new()));
    let (app, bad, last, chosen) = (
        Arc::clone(&app_bytes),
        Arc::clone(&refused),
        Arc::clone(&last_request),
        Arc::clone(&groups),
    );
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let (acceptor, reply, app, bad, last, chosen) = (
                acceptor.clone(),
                reply.clone(),
                Arc::clone(&app),
                Arc::clone(&bad),
                Arc::clone(&last),
                Arc::clone(&chosen),
            );
            tokio::spawn(async move {
                match acceptor.accept(tcp).await {
                    Ok(mut tls) => {
                        let group = tls.get_ref().1.negotiated_key_exchange_group();
                        chosen.lock().unwrap().extend(group.map(|g| g.name()));
                        let garble = matches!(reply, Reply::BadRecord);
                        serve_one(&mut tls, reply, &app, &last).await;
                        if garble {
                            let _ = tls.get_mut().0.write_all(b"not a TLS record").await;
                            let _ = tls.get_mut().0.shutdown().await;
                        }
                    }
                    Err(_) => {
                        bad.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    Server {
        addr,
        cert,
        app_bytes,
        refused,
        last_request,
        groups,
    }
}

fn transport(addr: &str, pins: &Arc<PinStore>, policy: AddrPolicy) -> Transport {
    let addr = ServerAddr::parse(addr, policy).unwrap();
    Transport::new(addr, Arc::clone(pins), TransportOptions::default()).unwrap()
}

fn login() -> LoginRequest {
    LoginRequest {
        username: "alice".to_owned(),
        password: SecretString::from("canary-password-7f3a".to_owned()),
    }
}

fn signed_in(outcome: LoginOutcome) -> String {
    match outcome {
        LoginOutcome::SignedIn { token, .. } => token.expose_secret().to_owned(),
        other => panic!("expected sign-in, got {other:?}"),
    }
}

#[tokio::test]
async fn first_use_pauses_before_any_byte_then_confirm_connects() {
    let server = start_tls(login_ok()).await;
    let pins = Arc::new(PinStore::new(None));
    let t = transport(&server.addr.to_string(), &pins, AddrPolicy::default());

    let err = t.login(&login()).await.unwrap_err().error;
    let TransportError::PinRejected(pending) = err else {
        panic!("expected a pin prompt, got {err:?}");
    };
    assert!(!pending.is_change());
    assert_eq!(pending.fingerprint(), fingerprint_hex(server.cert.as_ref()));
    assert!(
        pins.pin(pending.server_key()).is_none(),
        "deciding wrote a pin"
    );
    assert_eq!(
        server.app_bytes.load(Ordering::SeqCst),
        0,
        "bytes reached an unconfirmed server"
    );
    // The server task records the aborted handshake asynchronously.
    for _ in 0..100 {
        if server.refused.load(Ordering::SeqCst) >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(server.refused.load(Ordering::SeqCst) >= 1);
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);

    pins.confirm(&pending).unwrap();
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
    assert!(server.app_bytes.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn an_invite_link_answers_the_first_use_of_the_server_it_names() {
    let server = start_tls(login_ok()).await;
    let pins = Arc::new(PinStore::new(None));
    let t = transport(&server.addr.to_string(), &pins, AddrPolicy::default());
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();

    pins.vouch(addr.key(), &fingerprint_hex(b"another certificate"));
    let err = t.login(&login()).await.unwrap_err().error;
    assert!(matches!(err, TransportError::PinRejected(_)), "{err:?}");
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);
    assert_eq!(pins.pin(addr.key()), None);

    let shown = fingerprint_hex(server.cert.as_ref());
    pins.vouch(addr.key(), &shown);
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
    assert_eq!(pins.pin(addr.key()), Some(shown));
}

#[tokio::test]
async fn pinned_certificate_is_trusted() {
    let server = start_tls(login_ok()).await;
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    let mut snapshot = PinSnapshot::default();
    snapshot.certs.insert(
        addr.key().as_str().to_owned(),
        fingerprint_hex(server.cert.as_ref()),
    );
    let pins = Arc::new(PinStore::from_snapshot(snapshot, None).unwrap());
    let t = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
}

#[tokio::test]
async fn changed_certificate_pauses_and_keeps_the_old_pin() {
    let server = start_tls(login_ok()).await;
    let addr = ServerAddr::parse(
        &format!("localhost:{}", server.addr.port()),
        AddrPolicy::default(),
    )
    .unwrap();
    let old = fingerprint_hex(b"a different certificate");
    let mut snapshot = PinSnapshot::default();
    snapshot
        .certs
        .insert(addr.key().as_str().to_owned(), old.clone());
    let pins = Arc::new(PinStore::from_snapshot(snapshot, None).unwrap());
    let t = Transport::new(addr.clone(), Arc::clone(&pins), TransportOptions::default()).unwrap();

    let err = t.login(&login()).await.unwrap_err().error;
    let TransportError::PinRejected(pending) = err else {
        panic!("expected a pin prompt, got {err:?}");
    };
    assert_eq!(pending.previous(), Some(old.as_str()));
    assert_eq!(pins.pin(addr.key()), Some(old));
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn websocket_pauses_on_first_use_and_echoes_after_confirm() {
    let server = start_tls(Reply::WsEcho).await;
    let pins = Arc::new(PinStore::new(None));
    let t = transport(&server.addr.to_string(), &pins, AddrPolicy::default());

    let err = t.connect_ws().await.unwrap_err();
    let TransportError::PinRejected(pending) = err else {
        panic!("expected a pin prompt, got {err:?}");
    };
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);
    pins.confirm(&pending).unwrap();

    let (mut reader, mut writer) = t.connect_ws().await.unwrap();
    writer
        .send_text(r#"{"type":"ping"}"#.to_owned())
        .await
        .unwrap();
    assert_eq!(
        reader.next().await.unwrap(),
        WsEvent::Text(r#"{"type":"ping"}"#.to_owned())
    );
    let oversize = "x".repeat(owncord_proto::MAX_WS_MESSAGE_BYTES + 1);
    assert!(matches!(
        writer.send_text(oversize).await,
        Err(TransportError::BodyTooLarge { .. })
    ));
    writer.close().await.unwrap();
}

#[tokio::test]
async fn redirects_are_errors_not_followed() {
    let server = start_tls(http("302 Found", "Location: https://evil.example/\r\n", "")).await;
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    let mut snapshot = PinSnapshot::default();
    snapshot.certs.insert(
        addr.key().as_str().to_owned(),
        fingerprint_hex(server.cert.as_ref()),
    );
    let pins = Arc::new(PinStore::from_snapshot(snapshot, None).unwrap());
    let t = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    assert!(matches!(
        t.login(&login()).await.unwrap_err().error,
        TransportError::Redirect
    ));
}

async fn pinned(reply: Reply) -> (Server, Transport) {
    pinned_with(reply, TransportOptions::default()).await
}

async fn pinned_with(reply: Reply, options: TransportOptions) -> (Server, Transport) {
    pin(start_tls(reply).await, options)
}

fn pin(server: Server, options: TransportOptions) -> (Server, Transport) {
    let addr = ServerAddr::parse(&server.addr.to_string(), AddrPolicy::default()).unwrap();
    let mut snapshot = PinSnapshot::default();
    snapshot.certs.insert(
        addr.key().as_str().to_owned(),
        fingerprint_hex(server.cert.as_ref()),
    );
    let pins = Arc::new(PinStore::from_snapshot(snapshot, None).unwrap());
    let t = Transport::new(addr, pins, options).unwrap();
    (server, t)
}

#[tokio::test]
async fn a_server_that_knows_the_hybrid_group_gets_it() {
    let (server, t) = pinned(login_ok()).await;
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
    assert_eq!(*server.groups.lock().unwrap(), [NamedGroup::X25519MLKEM768]);
}

#[tokio::test]
async fn a_server_without_the_hybrid_group_still_connects() {
    let classical = CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519],
        ..aws_lc_rs::default_provider()
    };
    let server = start_tls_with(login_ok(), classical).await;
    let (server, t) = pin(server, TransportOptions::default());
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
    assert_eq!(*server.groups.lock().unwrap(), [NamedGroup::X25519]);
}

/// A page of long messages over a slow line takes longer than one request
/// timeout: it goes on while pieces come, and ends when they stop.
#[tokio::test]
async fn a_read_goes_on_while_its_answer_keeps_coming() {
    let options = TransportOptions {
        request_timeout: Duration::from_secs(1),
        ..TransportOptions::default()
    };
    let slow = |named| Reply::Slow {
        body: "[1,2]",
        named,
        gap: Duration::from_millis(300),
    };
    let (_s, t) = pinned_with(slow(5), options).await;
    assert_eq!(t.get("/api/v1/x", None, None).await.unwrap(), b"[1,2]");

    let (_s, t) = pinned_with(slow(6), options).await;
    assert!(matches!(
        t.get("/api/v1/x", None, None).await,
        Err(TransportError::Timeout(_))
    ));
}

#[tokio::test]
async fn oversize_bodies_are_refused() {
    // Declared too large.
    let big = "x".repeat(2048);
    let (_s, t) = pinned(http("200 OK", "", &big)).await;
    assert!(matches!(
        t.get("/api/v1/health", None, Some(1024)).await,
        Err(TransportError::BodyTooLarge { cap: 1024 })
    ));
    // No length, caught by the counting read.
    let raw = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{big}").into_bytes();
    let (_s, t) = pinned(Reply::Http(raw)).await;
    assert!(matches!(
        t.get("/api/v1/health", None, Some(1024)).await,
        Err(TransportError::BodyTooLarge { cap: 1024 })
    ));
}

/// A filter's page is told apart from the page of a proxy whose server is
/// down, on REST calls and on the upgrade.
#[tokio::test]
async fn a_filters_page_is_not_a_servers_refusal() {
    let page = |status: &str| {
        let raw = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: 6\r\nConnection: close\r\n\r\n<html>"
        );
        Reply::Http(raw.into_bytes())
    };
    for status in ["200 OK", "403 Forbidden", "429 Too Many Requests"] {
        let (_s, t) = pinned(page(status)).await;
        let filtered = t.filtered();
        assert!(!*filtered.borrow());
        let err = t.get("/api/v1/health", None, None).await.unwrap_err();
        assert_eq!(err.unreached(), Some(Unreached::Filtered), "{status}");
        let unsure = err.may_have_been_carried_out();
        assert_eq!(unsure, status == "200 OK", "{status}");
        assert!(*filtered.borrow());
    }
    let (_s, t) = pinned(page("403 Forbidden")).await;
    let err = t.connect_ws().await.map(|_| ()).unwrap_err();
    assert!(matches!(err, TransportError::WebPage { .. }), "{err:?}");

    let (_s, t) = pinned(page("502 Bad Gateway")).await;
    let err = t.get("/api/v1/health", None, None).await.unwrap_err();
    assert_eq!(err.unreached(), Some(Unreached::Down));
    assert!(!*t.filtered().borrow(), "the server is only down");
    let (_s, t) = pinned(http("403 Forbidden", "", "{}")).await;
    let err = t.get("/api/v1/health", None, None).await.unwrap_err();
    assert_eq!(err.unreached(), None, "the server's own refusal");
}

#[tokio::test]
async fn a_web_page_is_no_reply() {
    for kind in ["text/html; charset=utf-8", "Application/XHTML+xml"] {
        let raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n<html>"
        );
        let (_s, t) = pinned(Reply::Http(raw.into_bytes())).await;
        let err = t
            .delete("/api/v1/users/7/block", None, None)
            .await
            .unwrap_err();
        assert!(
            matches!(err, TransportError::WebPage { .. }),
            "{kind}: {err:?}"
        );
    }
    let (_s, t) = pinned(http("204 No Content", "", "")).await;
    assert!(t.delete("/api/v1/users/7/block", None, None).await.is_ok());
}

#[tokio::test]
async fn a_full_server_names_its_wait() {
    let (_s, t) = pinned(http("503 Service Unavailable", "Retry-After: 30\r\n", "{}")).await;
    assert!(matches!(
        t.connect_ws().await,
        Err(TransportError::Busy { retry_after }) if retry_after.as_secs() == 30
    ));
    let (_s, t) = pinned(http("503 Service Unavailable", "", "{}")).await;
    assert!(matches!(
        t.connect_ws().await,
        Err(TransportError::Http { status: 503, .. })
    ));
}

#[tokio::test]
async fn sign_in_refusals_keep_the_text_apart_from_the_error() {
    let (_s, t) = pinned(http(
        "401 Unauthorized",
        "",
        r#"{"error":"INVALID_CREDENTIALS","message":"canary-server-text","appeal_contact":"canary-contact"}"#,
    ))
    .await;
    let err = t.login(&login()).await.unwrap_err();
    assert!(matches!(
        err.error,
        TransportError::Http {
            status: 401,
            api_code: Some(RestErrorCode::InvalidCredentials)
        }
    ));
    assert_eq!(err.refusal.message, "canary-server-text");
    assert_eq!(
        err.refusal.appeal_contact.as_deref(),
        Some("canary-contact")
    );
    assert!(!format!("{err} {err:?}").contains("canary"));

    // Any other call gives the code only.
    let (_s, t) = pinned(http(
        "403 Forbidden",
        "",
        r#"{"error":"FORBIDDEN","message":"canary-server-text"}"#,
    ))
    .await;
    let err = t.get("/api/v1/channels", None, None).await.unwrap_err();
    assert!(!format!("{err} {err:?}").contains("canary"));
}

/// The connection dies after a recovery was sent, with a plain close or a
/// broken TLS record: the server may have carried it out.
#[tokio::test]
async fn a_connection_lost_after_the_request_is_not_a_failed_connection() {
    let request = RecoverRequest {
        username: "nora".to_owned(),
        kit_secret: SecretString::from("kit"),
        new_password: SecretString::from("pw"),
    };
    for reply in [Reply::Hangup, Reply::BadRecord] {
        let (s, t) = pinned(reply).await;
        let err = t.recover(&request).await.unwrap_err();
        assert!(
            s.app_bytes.load(Ordering::SeqCst) > 0,
            "the request arrived"
        );
        assert!(err.error.may_have_been_carried_out(), "{:?}", err.error);
    }
}

/// Nothing of a registration or recovery leaves before the certificate is
/// trusted.
#[tokio::test]
async fn register_and_recover_send_nothing_before_trust() {
    let s = start_tls(login_ok()).await;
    let t = transport(
        &s.addr.to_string(),
        &Arc::new(PinStore::new(None)),
        AddrPolicy::default(),
    );
    let register = t
        .register(&RegisterRequest {
            username: "nora".to_owned(),
            password: SecretString::from("pw"),
            invite_code: SecretString::from("code"),
        })
        .await
        .unwrap_err();
    let recover = t
        .recover(&RecoverRequest {
            username: "nora".to_owned(),
            kit_secret: SecretString::from("kit"),
            new_password: SecretString::from("pw"),
        })
        .await
        .unwrap_err();
    for e in [register, recover] {
        assert!(matches!(e.error, TransportError::PinRejected(_)));
        assert!(!e.error.may_have_been_carried_out());
    }
    assert_eq!(s.app_bytes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn register_recover_and_server_info_use_their_routes_without_a_token() {
    let (s, t) = pinned(http("202 Accepted", "", r#"{"status":"pending_approval"}"#)).await;
    let outcome = t
        .register(&RegisterRequest {
            username: "nora".to_owned(),
            password: SecretString::from("pw"),
            invite_code: SecretString::from("code"),
        })
        .await
        .unwrap();
    assert!(matches!(outcome, RegisterOutcome::PendingApproval));
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("POST /api/v1/auth/register HTTP/1.1"),
        "{seen}"
    );
    assert!(!seen.to_ascii_lowercase().contains("authorization"));

    let (s, t) = pinned(login_ok()).await;
    let outcome = t
        .recover(&RecoverRequest {
            username: "nora".to_owned(),
            kit_secret: SecretString::from("kit"),
            new_password: SecretString::from("pw"),
        })
        .await
        .unwrap();
    assert_eq!(signed_in(outcome), "tok-123");
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("POST /api/v1/auth/recover HTTP/1.1"),
        "{seen}"
    );

    let (s, t) = pinned(http(
        "200 OK",
        "",
        r#"{"name":"Friends","protocol_epoch":2,"registration_mode":"closed"}"#,
    ))
    .await;
    let info = t.server_info().await.unwrap();
    assert_eq!(info.protocol_epoch, Some(2));
    assert_eq!(info.registration_mode, RegistrationMode::Closed);
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("GET /api/v1/server-info HTTP/1.1"),
        "{seen}"
    );
}

/// A kept session is asked about with its token as the bearer, under the
/// name the servers' device lists know.
#[tokio::test]
async fn the_current_user_is_asked_with_the_bearer() {
    let body = r#"{"id":7,"username":"nora","display_name":null,"role_id":4}"#;
    let (s, t) = pinned(http("200 OK", "", body)).await;
    let user = t
        .current_user(&SecretString::from("tok-123"))
        .await
        .unwrap();
    assert_eq!((user.id.get(), user.username.as_str()), (7, "nora"));
    let seen = s.last_request.lock().unwrap().to_ascii_lowercase();
    assert!(seen.starts_with("get /api/v1/auth/me http/1.1"), "{seen}");
    assert!(seen.contains("authorization: bearer tok-123"), "{seen}");
    assert!(seen.contains("user-agent: owncord-client/"), "{seen}");
}

#[tokio::test]
async fn foreign_origin_is_refused_before_connecting() {
    let (server, t) = pinned(login_ok()).await;
    for bad in ["https://evil.example/api/v1/x", "//evil.example/x"] {
        assert!(matches!(
            t.get(bad, None, None).await,
            Err(TransportError::ForeignOrigin)
        ));
    }
    assert_eq!(server.app_bytes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plain_http_works_only_to_loopback_in_developer_mode() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let Reply::Http(bytes) = login_ok() else {
        unreachable!()
    };
    tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        read_request(&mut tcp).await;
        tcp.write_all(&bytes).await.unwrap();
        tcp.shutdown().await.unwrap();
    });
    let url = format!("http://127.0.0.1:{port}");
    assert!(ServerAddr::parse(&url, AddrPolicy::default()).is_err());
    let pins = Arc::new(PinStore::new(None));
    let dev = AddrPolicy {
        allow_plain_loopback: true,
    };
    let t = transport(&url, &pins, dev);
    assert!(!t.addr().is_tls());
    assert_eq!(signed_in(t.login(&login()).await.unwrap()), "tok-123");
}

#[tokio::test]
async fn stream_end_without_close_frame_is_closed_without_code() {
    let (_server, t) = pinned(Reply::WsDrop).await;
    let (mut reader, _writer) = t.connect_ws().await.unwrap();
    assert_eq!(reader.next().await.unwrap(), WsEvent::Closed { code: None });
    assert!(matches!(reader.next().await, Err(TransportError::Closed)));
}

#[tokio::test]
async fn patch_json_sends_a_patch_with_the_body_and_the_bearer() {
    let (s, t) = pinned(http("200 OK", "", r#"{"id":7}"#)).await;
    let token = SecretString::from("tok-abc");
    let body = t
        .patch_json(
            "/api/v1/users/me",
            &serde_json::json!({"username": "me", "about": ""}),
            Some(&token),
            Some(1024),
        )
        .await
        .unwrap();
    assert_eq!(body, br#"{"id":7}"#);
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("PATCH /api/v1/users/me HTTP/1.1"),
        "{seen}"
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("authorization: bearer tok-abc")
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("content-type: application/json")
    );
    // Key order depends on whether a workspace build turns on
    // serde_json's `preserve_order` (G-423): compare the parsed body.
    let sent = seen.rsplit("\r\n\r\n").next().unwrap_or_default();
    let sent: serde_json::Value = serde_json::from_str(sent).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"username": "me", "about": ""}),
        "{seen}"
    );
}

#[tokio::test]
async fn patch_json_errors_carry_status_and_code() {
    let (_s, t) = pinned(http(
        "403 Forbidden",
        "",
        r#"{"error":"TIMED_OUT","message":"canary"}"#,
    ))
    .await;
    let err = t
        .patch_json("/api/v1/users/me", &serde_json::json!({}), None, Some(1024))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TransportError::Http {
            status: 403,
            api_code: Some(RestErrorCode::TimedOut)
        }
    ));
}

#[tokio::test]
async fn put_json_sends_a_put_with_the_body_and_the_bearer() {
    let (s, t) = pinned(http(
        "200 OK",
        "",
        r#"{"allow_member_dms":false,"message_requests":true}"#,
    ))
    .await;
    let token = SecretString::from("tok-abc");
    let body = t
        .put_json(
            "/api/v1/users/me/privacy",
            &serde_json::json!({"allow_member_dms": false, "message_requests": true}),
            Some(&token),
            Some(1024),
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({"allow_member_dms": false, "message_requests": true})
    );
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("PUT /api/v1/users/me/privacy HTTP/1.1"),
        "{seen}"
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("authorization: bearer tok-abc")
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("content-type: application/json")
    );
    // Parsed, not compared as text (G-423).
    let sent = seen.rsplit("\r\n\r\n").next().unwrap_or_default();
    let sent: serde_json::Value = serde_json::from_str(sent).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"allow_member_dms": false, "message_requests": true}),
        "{seen}"
    );
}

#[tokio::test]
async fn put_json_errors_carry_status_and_code() {
    let (_s, t) = pinned(http(
        "429 Too Many Requests",
        "",
        r#"{"error":"RATE_LIMITED","message":"canary"}"#,
    ))
    .await;
    let err = t
        .put_json(
            "/api/v1/users/me/privacy",
            &serde_json::json!({}),
            None,
            Some(1024),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TransportError::Http {
            status: 429,
            api_code: Some(RestErrorCode::RateLimited)
        }
    ));
}

#[tokio::test]
async fn delete_sends_a_delete_with_the_bearer_and_no_body() {
    let (s, t) = pinned(http("200 OK", "", r#"{"message":"user unblocked"}"#)).await;
    let token = SecretString::from("tok-abc");
    t.delete("/api/v1/blocks/7", Some(&token), Some(1024))
        .await
        .unwrap();
    let seen = s.last_request.lock().unwrap().clone();
    assert!(
        seen.starts_with("DELETE /api/v1/blocks/7 HTTP/1.1"),
        "{seen}"
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("authorization: bearer tok-abc")
    );
    assert!(
        seen.rsplit("\r\n\r\n")
            .next()
            .unwrap_or_default()
            .is_empty()
    );
}
