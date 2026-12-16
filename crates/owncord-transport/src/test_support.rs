//! A local TLS WebSocket server for tests (feature `test-support`): the
//! scripted fake server in `owncord-testserver` accepts the client's real
//! pinned connections through it. Never used by production code; it only
//! accepts connections, it never dials (TLS-1).

use std::net::SocketAddr;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use owncord_proto::MAX_WS_MESSAGE_BYTES;
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::error::TransportError;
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
