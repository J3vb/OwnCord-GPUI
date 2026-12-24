//! Test-only network helpers (feature `test-support`), never used by
//! production code:
//!
//! - [`TlsWsListener`]: a local TLS WebSocket server. The scripted fake
//!   server in `owncord-testserver` accepts the client's real pinned
//!   connections through it; it only accepts, it never dials (TLS-1).
//! - [`TcpRelay`]: a loopback relay a test puts between the client and a
//!   real server to cut connections; it dials only the upstream address
//!   the test gave it.
//! - [`pending_cert`]: a certificate prompt as the pin check raises it, for
//!   tests of the screens that answer one.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures_util::{SinkExt, StreamExt};
use owncord_proto::MAX_WS_MESSAGE_BYTES;
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::addr::ServerKey;
use crate::error::TransportError;
use crate::pins::PendingCert;
use crate::provider::crypto_provider;

/// A TLS listener on `127.0.0.1` with a caller-supplied certificate.
pub struct TlsWsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    addr: SocketAddr,
}

impl std::fmt::Debug for TlsWsListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsWsListener")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl TlsWsListener {
    /// Binds a loopback port serving `cert_der` with the PKCS#8 `key_der`.
    ///
    /// # Errors
    ///
    /// [`TransportError::Tls`] for a bad certificate or key,
    /// [`TransportError::Io`] when the port cannot be bound.
    pub async fn bind(cert_der: Vec<u8>, key_der: Vec<u8>) -> Result<Self, TransportError> {
        let cert = CertificateDer::from(cert_der);
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
        let mut config = ServerConfig::builder_with_provider(crypto_provider())
            .with_safe_default_protocol_versions()
            .map_err(|_| TransportError::Tls)?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|_| TransportError::Tls)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| TransportError::Io(e.kind()))?;
        let addr = listener
            .local_addr()
            .map_err(|e| TransportError::Io(e.kind()))?;
        Ok(Self {
            listener,
            acceptor: TlsAcceptor::from(Arc::new(config)),
            addr,
        })
    }

    /// The bound address.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Accepts the next TCP connection, completes TLS and the WebSocket
    /// upgrade. Cancel-safe while waiting for a TCP connection.
    ///
    /// # Errors
    ///
    /// [`TransportError::Io`] when accepting fails; a failed TLS or upgrade
    /// handshake (a client that refused the certificate) is
    /// [`TransportError::Tls`].
    pub async fn accept(&self) -> Result<ServerWs, TransportError> {
        let (tcp, _) = self
            .listener
            .accept()
            .await
            .map_err(|e| TransportError::Io(e.kind()))?;
        let tls = self
            .acceptor
            .accept(tcp)
            .await
            .map_err(|_| TransportError::Tls)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_WS_MESSAGE_BYTES));
        let ws = tokio_tungstenite::accept_async_with_config(tls, Some(config))
            .await
            .map_err(|_| TransportError::Tls)?;
        Ok(ServerWs { ws })
    }
}

/// The server end of one accepted WebSocket.
pub struct ServerWs {
    ws: WebSocketStream<TlsStream<TcpStream>>,
}

impl std::fmt::Debug for ServerWs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerWs").finish_non_exhaustive()
    }
}

impl ServerWs {
    /// The next text frame; `None` once the client closed or the connection
    /// failed. Non-text frames are skipped (pings are answered by the
    /// library while this is polled). Cancel-safe.
    pub async fn recv(&mut self) -> Option<String> {
        loop {
            match self.ws.next().await {
                Some(Ok(Message::Text(t))) => return Some(t.as_str().to_owned()),
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// Sends one text frame.
    ///
    /// # Errors
    ///
    /// [`TransportError::Closed`] when the connection is gone.
    pub async fn send(&mut self, text: String) -> Result<(), TransportError> {
        self.ws
            .send(Message::Text(text.into()))
            .await
            .map_err(|_| TransportError::Closed)
    }

    /// Sends a close frame with `code` and flushes.
    pub async fn close(mut self, code: u16) {
        let frame = CloseFrame {
            code: CloseCode::from(code),
            reason: "".into(),
        };
        let _ = self.ws.send(Message::Close(Some(frame))).await;
        let _ = self.ws.flush().await;
    }

    /// Drops the TCP connection without a close frame (a network cut).
    pub fn cut(self) {
        drop(self);
    }
}

/// A loopback TCP relay to one upstream address that a test controls: the
/// real-server scenarios put it between the client and the server to cut
/// connections without a close frame (a network cut), or to hold what the
/// server sends so it is still in flight when the client acts. Test-only;
/// it dials only the upstream address the test gave it.
pub struct TcpRelay {
    addr: SocketAddr,
    state: Arc<RelayState>,
    accept: tokio::task::JoinHandle<()>,
}

struct RelayState {
    upstream: SocketAddr,
    /// While set, accepted connections are dropped at once.
    down: AtomicBool,
    /// Bumped by every cut; live connections end on a change.
    cuts: watch::Sender<u64>,
    /// While `true`, bytes from the server wait in the relay.
    hold: watch::Sender<bool>,
    /// Bytes from the server read while held.
    held_bytes: AtomicUsize,
    /// Connections relayed so far.
    accepted: AtomicUsize,
}

impl std::fmt::Debug for TcpRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TcpRelay")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl TcpRelay {
    /// Binds a loopback port that relays every connection to `upstream`.
    ///
    /// # Errors
    ///
    /// [`TransportError::Io`] when the port cannot be bound.
    pub async fn start(upstream: SocketAddr) -> Result<Self, TransportError> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| TransportError::Io(e.kind()))?;
        let addr = listener
            .local_addr()
            .map_err(|e| TransportError::Io(e.kind()))?;
        let state = Arc::new(RelayState {
            upstream,
            down: AtomicBool::new(false),
            cuts: watch::channel(0).0,
            hold: watch::channel(false).0,
            held_bytes: AtomicUsize::new(0),
            accepted: AtomicUsize::new(0),
        });
        let accept = tokio::spawn(relay_accept(listener, Arc::clone(&state)));
        Ok(Self {
            addr,
            state,
            accept,
        })
    }

    /// The address clients dial.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Drops every live connection without a close frame.
    pub fn cut(&self) {
        self.state.cuts.send_modify(|g| *g += 1);
    }

    /// While `down`, new connections are accepted and dropped at once, so
    /// the client stays away; [`TcpRelay::cut`] ends the live ones.
    pub fn set_down(&self, down: bool) {
        self.state.down.store(down, Ordering::SeqCst);
    }

    /// While `hold`, bytes from the server are read but not passed on;
    /// releasing passes them on in order. Bytes to the server always flow.
    pub fn set_hold(&self, hold: bool) {
        if hold {
            self.state.held_bytes.store(0, Ordering::SeqCst);
        }
        self.state.hold.send_replace(hold);
    }

    /// Bytes from the server read since the last [`TcpRelay::set_hold`]
    /// with `true`.
    pub fn held_bytes(&self) -> usize {
        self.state.held_bytes.load(Ordering::SeqCst)
    }

    /// Connections relayed so far (not counting those dropped while down).
    pub fn accepted(&self) -> usize {
        self.state.accepted.load(Ordering::SeqCst)
    }
}

impl Drop for TcpRelay {
    fn drop(&mut self) {
        self.accept.abort();
        self.cut();
    }
}

#[expect(clippy::disallowed_methods, reason = "TLS-1: this crate dials")]
async fn relay_accept(listener: TcpListener, state: Arc<RelayState>) {
    // Connection tasks end on a cut, or when either side closes; the drop
    // of the relay cuts them all.
    while let Ok((inbound, _)) = listener.accept().await {
        if state.down.load(Ordering::SeqCst) {
            drop(inbound);
            continue;
        }
        state.accepted.fetch_add(1, Ordering::SeqCst);
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let mut cuts = state.cuts.subscribe();
            let Ok(outbound) = TcpStream::connect(state.upstream).await else {
                return;
            };
            let (in_read, in_write) = inbound.into_split();
            let (out_read, out_write) = outbound.into_split();
            // Every arm only reads, writes or waits; dropping the losers
            // drops the sockets, which is the cut.
            tokio::select! {
                () = relay_pump(in_read, out_write, None) => {}
                () = relay_pump(out_read, in_write, Some(&state)) => {}
                _ = cuts.changed() => {}
            }
        });
    }
}

/// Copies one direction until EOF or an error; with `held`, waits while
/// the relay holds server bytes.
async fn relay_pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    held: Option<&RelayState>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut hold = held.map(|s| s.hold.subscribe());
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if let (Some(state), Some(hold)) = (held, hold.as_mut()) {
            if *hold.borrow() {
                state.held_bytes.fetch_add(n, Ordering::SeqCst);
            }
            if hold.wait_for(|h| !*h).await.is_err() {
                return;
            }
        }
        if to
            .write_all(buf.get(..n).unwrap_or_default())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// A certificate prompt for `server_key` (`host:port`) presenting
/// `fingerprint`, replacing the pin `previous` when one is given.
pub fn pending_cert(server_key: &str, fingerprint: &str, previous: Option<&str>) -> PendingCert {
    PendingCert::for_test_support(
        ServerKey::for_test_support(server_key),
        fingerprint,
        previous,
    )
}
