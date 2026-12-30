//! Kept connections against a local server that can be told to misbehave,
//! over a wire that can go dead without a word.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use h2::Reason;
use h2::server::SendResponse;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::tungstenite::{Bytes, http};

use super::*;
use crate::addr::AddrPolicy;
use crate::media::MediaKind;
use crate::pins::PendingCert;
use crate::transport::Transport;

const PATH: &str = "/api/v1/x";
const PICTURE: &str = "/api/v1/files/a/thumb";

/// What the server does with one request.
#[derive(Clone, Copy)]
enum Act {
    Answer,
    Later(Duration),
    /// Ends this request after so long, not the connection.
    Reset(Reason, Duration),
    /// Breaks the connection after so long.
    Break(Duration),
    /// Sends half of the body, then breaks the connection.
    Half,
}

const RESET: Act = Act::Reset(Reason::INTERNAL_ERROR, Duration::ZERO);

/// The server's end: what it counts and what it was told.
#[derive(Clone, Default)]
struct Told {
    /// TCP connections, and those that got through their handshake.
    dials: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
    /// For the next requests; it answers all others.
    acts: Arc<Mutex<VecDeque<Act>>>,
    /// Which of its two certificates it shows.
    cert: Arc<AtomicUsize>,
}

struct Server {
    transport: Transport,
    pins: Arc<PinStore>,
    told: Told,
    /// The first so many connections carry nothing any more.
    dead: watch::Sender<usize>,
}

impl Server {
    /// Connections that got through their handshake, and requests on them.
    fn seen(&self) -> (usize, usize) {
        let count = |n: &AtomicUsize| n.load(Ordering::SeqCst);
        (count(&self.told.connections), count(&self.told.requests))
    }

    fn dials(&self) -> usize {
        self.told.dials.load(Ordering::SeqCst)
    }

    /// How many clients were made to keep connections.
    fn made(&self) -> u64 {
        self.transport.kept.state().made
    }

    fn will(&self, acts: &[Act]) {
        self.told.acts.lock().unwrap().extend(acts);
    }

    async fn get(&self) -> Result<Vec<u8>, TransportError> {
        self.transport.get(PATH, None, None).await
    }

    async fn picture(&self) -> Result<Vec<u8>, TransportError> {
        let kind = Some(MediaKind::Image);
        let reply = self.transport.get_media(PICTURE, None, kind, 64).await;
        reply.map(|reply| reply.bytes)
    }

    async fn change(&self) -> Result<Vec<u8>, TransportError> {
        let body = serde_json::json!({});
        self.transport.post_json(PATH, &body, None, None).await
    }

    fn key(&self) -> ServerKey {
        self.transport.addr().key().clone()
    }

    /// The certificate it is asked about.
    async fn question(&self) -> PendingCert {
        rejected(self.get().await)
    }
}

fn rejected<T: std::fmt::Debug>(reply: Result<T, TransportError>) -> PendingCert {
    match reply {
        Err(TransportError::PinRejected(pending)) => pending,
        other => panic!("expected a pin prompt, got {other:?}"),
    }
}

/// Passes bytes until the connection is one of the dead ones.
async fn pass(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    number: usize,
    dead: watch::Receiver<usize>,
) {
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        if number > *dead.borrow() && to.write_all(&buf[..n]).await.is_err() {
            return;
        }
    }
}

async fn wire(number: usize, near: TcpStream, server: u16, dead: watch::Receiver<usize>) {
    let far = TcpStream::connect(("127.0.0.1", server)).await.unwrap();
    let ((near_in, near_out), (far_in, far_out)) = (near.into_split(), far.into_split());
    tokio::join!(
        pass(near_in, far_out, number, dead.clone()),
        pass(far_in, near_out, number, dead),
    );
}

async fn reply(mut respond: SendResponse<Bytes>, wait: Duration) {
    tokio::time::sleep(wait).await;
    let sent = respond.send_response(http::Response::new(()), false);
    if let Ok(mut body) = sent {
        let _ = body.send_data("{}".into(), true);
    }
}

async fn http2(tls: TlsStream<TcpStream>, told: Told) {
    let Ok(mut h2) = h2::server::handshake(tls).await else {
        return;
    };
    while let Some(Ok((_, mut respond))) = h2.accept().await {
        told.requests.fetch_add(1, Ordering::SeqCst);
        let act = told.acts.lock().unwrap().pop_front();
        let ends = match act.unwrap_or(Act::Answer) {
            Act::Answer => {
                reply(respond, Duration::ZERO).await;
                continue;
            }
            Act::Later(wait) => {
                tokio::spawn(reply(respond, wait));
                continue;
            }
            Act::Reset(why, wait) => {
                tokio::spawn(async move {
                    tokio::time::sleep(wait).await;
                    respond.send_reset(why);
                });
                continue;
            }
            Act::Break(wait) => wait,
            Act::Half => {
                let response = http::Response::new(());
                let mut body = respond.send_response(response, false).unwrap();
                body.send_data("{".into(), false).unwrap();
                // Time for the half to get there.
                let _ = tokio::time::timeout(Duration::from_millis(100), h2.accept()).await;
                return;
            }
        };
        // The connection answers pings until then.
        let _ = tokio::time::timeout(ends, h2.accept()).await;
        return;
    }
}

/// Answers in HTTP/1.1 and leaves the connection open.
async fn http1(mut tls: TlsStream<TcpStream>, told: Told) {
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n @ 1..) = tls.read(&mut buf).await {
        seen.extend_from_slice(&buf[..n]);
        if seen.ends_with(b"\r\n\r\n") {
            seen.clear();
            told.requests.fetch_add(1, Ordering::SeqCst);
            let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
            tls.write_all(answer).await.unwrap();
        }
    }
}

fn acceptor(protocol: &[u8]) -> TlsAcceptor {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    let mut config =
        rustls::ServerConfig::builder_with_provider(crate::provider::crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![ck.cert.der().clone()], key)
            .unwrap();
    config.alpn_protocols = vec![protocol.to_vec()];
    TlsAcceptor::from(Arc::new(config))
}

/// A server that speaks `protocol`; a read there may take `limit`.
async fn start(protocol: &'static [u8], limit: Duration) -> Server {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let inner = server.local_addr().unwrap().port();
    let told = Told::default();
    let certs = [acceptor(protocol), acceptor(protocol)];
    let tells = told.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = server.accept().await {
            tells.dials.fetch_add(1, Ordering::SeqCst);
            let acceptor = certs[tells.cert.load(Ordering::SeqCst)].clone();
            let tells = tells.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else {
                    return;
                };
                tells.connections.fetch_add(1, Ordering::SeqCst);
                if protocol == b"h2" {
                    http2(tls, tells).await;
                } else {
                    http1(tls, tells).await;
                }
            });
        }
    });

    let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = front.local_addr().unwrap().port();
    let (dead, dies) = watch::channel(0);
    tokio::spawn(async move {
        let mut number = 0;
        while let Ok((tcp, _)) = front.accept().await {
            number += 1;
            tokio::spawn(wire(number, tcp, inner, dies.clone()));
        }
    });

    let addr = ServerAddr::parse(&format!("localhost:{port}"), AddrPolicy::default()).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let options = TransportOptions {
        request_timeout: limit,
        ..TransportOptions::default()
    };
    let mut transport = Transport::new(addr, Arc::clone(&pins), options).unwrap();
    // Time enough for the proof when this process itself stands still.
    let proof = (Duration::from_millis(100), Duration::from_secs(2));
    Arc::get_mut(&mut transport.kept).unwrap().proof = proof;
    Server {
        transport,
        pins,
        told,
        dead,
    }
}

async fn trusted_with(protocol: &'static [u8], limit: Duration) -> Server {
    let server = start(protocol, limit).await;
    let pending = server.question().await;
    server.pins.confirm(&pending).unwrap();
    server
}

async fn trusted() -> Server {
    trusted_with(b"h2", TransportOptions::default().request_timeout).await
}

#[tokio::test]
async fn reads_share_one_connection_and_a_change_has_its_own() {
    let server = trusted().await;
    for _ in 0..3 {
        assert_eq!(server.get().await.unwrap(), b"{}");
    }
    assert_eq!(server.seen(), (1, 3));
    for _ in 0..2 {
        assert_eq!(server.change().await.unwrap(), b"{}");
    }
    assert_eq!(server.seen(), (3, 5));
}

#[tokio::test]
async fn pictures_and_a_test_of_the_connection_have_their_own() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.picture().await.unwrap();
    assert_eq!(server.seen(), (2, 2));
    server.get().await.unwrap();
    server.picture().await.unwrap();
    assert_eq!(server.seen(), (2, 4));
    server.transport.get_alone(PATH, None, None).await.unwrap();
    assert_eq!(server.seen(), (3, 5));
}

/// A kept connection never outlives the trust it was made under.
#[tokio::test]
async fn a_forgotten_pin_ends_the_kept_connection() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.pins.forget(&server.key());
    let pending = server.question().await;
    assert_eq!(server.seen(), (1, 1), "nothing was asked without trust");
    server.pins.confirm(&pending).unwrap();
    server.get().await.unwrap();
    assert_eq!(server.seen(), (2, 2));
}

#[tokio::test]
async fn another_pin_ends_the_kept_connections() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.picture().await.unwrap();
    let key = server.key();
    server.pins.forget(&key);
    let other = crate::pins::test_pending(&key);
    server.pins.confirm(&other).unwrap();
    assert!(server.question().await.is_change());
    assert!(rejected(server.picture().await).is_change());
    assert_eq!(server.seen(), (2, 2));
}

/// The pin that came back is a new decision, not the one from before.
#[tokio::test]
async fn a_pin_that_came_back_ends_the_kept_connection() {
    let server = start(b"h2", Duration::from_secs(15)).await;
    let pending = server.question().await;
    server.pins.confirm(&pending).unwrap();
    server.get().await.unwrap();
    server.pins.forget(&server.key());
    server.pins.confirm(&pending).unwrap();
    server.get().await.unwrap();
    assert_eq!(server.seen(), (2, 2));
}

/// Whatever sees another certificate, nothing goes over the old connections.
#[tokio::test]
async fn another_certificate_seen_by_a_change_ends_the_kept_connection() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.told.cert.store(1, Ordering::SeqCst);
    server.get().await.unwrap();
    assert_eq!(server.seen(), (1, 2), "nothing has seen it yet");
    assert!(rejected(server.change().await).is_change());
    let dials = server.dials();
    assert!(server.question().await.is_change());
    assert_eq!(server.seen(), (1, 2));
    assert_eq!(server.dials(), dials + 1, "a refused connect is final");
    // It was seen for a while only, and the user never took it.
    server.told.cert.store(0, Ordering::SeqCst);
    server.get().await.unwrap();
    assert_eq!(server.seen(), (2, 3));
}

/// The first handshake of an invite link pins the certificate by itself. A
/// connection from before that pin is not one to rely on.
#[tokio::test]
async fn a_connection_made_before_the_pin_is_not_kept() {
    let server = start(b"h2", Duration::from_secs(15)).await;
    let pending = server.question().await;
    let key = server.key();
    server.pins.vouch(&key, pending.fingerprint());
    server.get().await.unwrap();
    assert_eq!(server.made(), 0);
    server.pins.forget(&key);
    server.question().await;
    assert_eq!(server.seen(), (1, 1));
}

#[tokio::test]
async fn a_dead_connection_is_replaced_and_the_read_answered() {
    let server = trusted().await;
    server.get().await.unwrap();
    let made = server.made();
    // The two before were the question and the first read.
    server.dead.send(2).unwrap();
    let (one, two) = tokio::join!(server.get(), server.get());
    assert_eq!((one.unwrap(), two.unwrap()), (b"{}".into(), b"{}".into()));
    // Those that failed together did not close each other's new connection.
    assert_eq!(server.made(), made + 1);
    let (connections, requests) = server.seen();
    assert_eq!(requests, 3);
    server.get().await.unwrap();
    assert_eq!(server.seen(), (connections, 4));
}

/// The pictures went the same way: they need not find out by themselves.
#[tokio::test]
async fn a_dead_way_to_the_server_ends_the_connections_of_both_kinds() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.picture().await.unwrap();
    server.dead.send(3).unwrap();
    server.get().await.unwrap();
    let held: Vec<Reads> = server.transport.kept.state().held.keys().copied().collect();
    assert_eq!(held, [Reads::Api], "the new one, and none for pictures");
    server.picture().await.unwrap();
    assert_eq!(server.seen(), (4, 4));
}

#[test]
fn only_a_connection_that_was_made_is_worth_a_second_try() {
    let addr = ServerAddr::parse("chat.example.org", AddrPolicy::default()).unwrap();
    let pending = crate::pins::test_pending(addr.key());
    for again in [
        TransportError::Io(std::io::ErrorKind::ConnectionReset),
        TransportError::Timeout(Phase::Request),
        TransportError::Timeout(Phase::Body),
    ] {
        assert!(broke(&again), "{again:?}");
    }
    for last in [
        TransportError::Connect,
        TransportError::Dns,
        TransportError::Offline,
        TransportError::Tls,
        TransportError::Timeout(Phase::Connect),
        TransportError::PinRejected(pending),
        TransportError::Http {
            status: 503,
            api_code: None,
        },
        TransportError::BodyTooLarge { cap: 1 },
    ] {
        assert!(!broke(&last), "{last:?}");
    }
}

#[tokio::test]
async fn a_connection_that_breaks_in_the_body_is_replaced_too() {
    let server = trusted().await;
    server.will(&[Act::Half, Act::Answer, Act::Half]);
    assert_eq!(server.get().await.unwrap(), b"{}");
    assert_eq!(server.picture().await.unwrap(), b"{}");
    assert_eq!(server.seen(), (4, 4));
    // Once: the second failure is the answer.
    server.will(&[Act::Half, Act::Half]);
    assert!(server.get().await.is_err());
    assert_eq!(server.seen().1, 6);
    // Nor does the HTTP library ask again by itself.
    let refused = Act::Reset(Reason::REFUSED_STREAM, Duration::ZERO);
    server.will(&[refused, refused]);
    assert!(server.get().await.is_err());
    assert_eq!(server.seen().1, 8);
}

/// Edge case: the pin goes while a read is under way that then fails.
#[tokio::test]
async fn the_second_try_asks_for_the_trust_again() {
    let server = trusted().await;
    server.get().await.unwrap();
    let late = Duration::from_millis(500);
    server.will(&[Act::Reset(Reason::INTERNAL_ERROR, late)]);
    let forget = async {
        tokio::time::sleep(late / 2).await;
        server.pins.forget(&server.key());
    };
    let (read, ()) = tokio::join!(server.get(), forget);
    rejected(read);
    assert_eq!(server.seen(), (1, 2));
}

/// Edge case: another read is under way on the connection that is given up.
#[tokio::test]
async fn a_failed_read_leaves_the_others_and_the_pictures_alone() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.picture().await.unwrap();
    let made = server.made();
    let slow = Act::Later(Duration::from_millis(500));
    server.will(&[slow, RESET]);
    let (one, two) = tokio::join!(server.get(), server.get());
    assert_eq!((one.unwrap(), two.unwrap()), (b"{}".into(), b"{}".into()));
    assert_eq!(server.seen(), (3, 5), "only the failed one was asked again");
    server.picture().await.unwrap();
    assert_eq!(server.seen(), (3, 6));
    assert_eq!(server.made(), made + 1);
}

#[tokio::test]
async fn a_change_is_sent_once_even_when_its_connection_breaks() {
    let server = trusted().await;
    server.get().await.unwrap();
    server.will(&[Act::Break(Duration::ZERO), RESET, Act::Half]);
    for sent in 2..5 {
        assert!(server.change().await.is_err());
        assert_eq!(server.seen(), (sent, sent));
    }
}

/// Both tries together keep the limit of one read.
#[tokio::test]
async fn the_second_try_has_only_the_time_that_is_left() {
    let server = trusted_with(b"h2", Duration::from_millis(2500)).await;
    let breaks = Act::Break(Duration::from_millis(800));
    // Within a limit of its own, past the one of the read.
    server.will(&[breaks, Act::Later(Duration::from_millis(2100))]);
    let late = server.get().await;
    assert!(matches!(late, Err(TransportError::Timeout(_))), "{late:?}");
    assert_eq!(server.seen().1, 2);
}

#[tokio::test]
async fn with_little_time_left_there_is_no_second_try() {
    let server = trusted_with(b"h2", AGAIN_NEEDS - Duration::from_millis(1)).await;
    server.will(&[RESET]);
    assert!(server.get().await.is_err());
    assert_eq!(server.seen().1, 1);
}

/// HTTP/1.1 cannot tell a dead connection from a slow server.
#[tokio::test]
async fn a_server_with_http1_gets_a_connection_for_each_read() {
    let server = trusted_with(b"http/1.1", Duration::from_secs(15)).await;
    server.get().await.unwrap();
    server.get().await.unwrap();
    server.picture().await.unwrap();
    assert_eq!(server.seen(), (3, 3));
    assert_eq!(server.made(), 1);
    // Another way to the server may have more to offer.
    server.transport.kept.on_dial();
    server.transport.kept.on_dial();
    server.get().await.unwrap();
    assert_eq!(server.made(), 2);
}

#[tokio::test]
async fn dialling_again_leaves_the_old_connections_behind() {
    let server = trusted().await;
    server.get().await.unwrap();
    // The server speaks no WebSocket; that it is dialled is what counts.
    assert!(server.transport.connect_ws().await.is_err());
    server.get().await.unwrap();
    assert_eq!(server.seen(), (1, 2), "signing in comes before the first");
    assert!(server.transport.connect_ws().await.is_err());
    server.get().await.unwrap();
    assert_eq!(server.seen(), (2, 3));
}

/// A computer that slept finds its old connections dead.
#[tokio::test]
async fn a_gap_on_the_clock_makes_a_new_connection() {
    let server = trusted().await;
    let kept = &server.transport.kept;
    let get_at = async |now: SystemTime| {
        let read_under_the_lock = || {
            assert!(kept.state.try_lock().is_err());
            now
        };
        let lent = kept.lend(Reads::Api, read_under_the_lock).unwrap();
        let url = server.transport.addr().resolve(PATH).unwrap();
        let reply = lent.http.get(url).send().await.unwrap();
        reply.bytes().await.unwrap();
    };
    let now = SystemTime::now();
    get_at(now).await;
    get_at(now + KEPT_FOR / 2).await;
    get_at(now + KEPT_FOR).await;
    assert_eq!(server.seen(), (1, 3));
    get_at(now + KEPT_FOR * 3).await;
    assert_eq!(server.seen(), (2, 4));
    // Set back by hand: nothing says how long it really was.
    get_at(now).await;
    assert_eq!(server.seen(), (3, 5));
}
