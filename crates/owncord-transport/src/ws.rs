//! The WebSocket connection, split into a reader and a writer (section 4.5):
//! the reader always reads, so protocol pings are answered; the writer sends
//! with a per-frame timeout and is unusable after one expires.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use owncord_proto::{Envelope, MAX_SIGN_IN_BYTES, MAX_WS_MESSAGE_BYTES};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

use crate::error::{Phase, TransportError};
use crate::transport::Transport;

/// Deadline for sending one frame (section 4.5).
pub const WS_SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Deadline for the closing handshake.
pub const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Most resolved addresses tried per connect.
const MAX_CONNECT_ADDRS: usize = 8;

/// Shortest deadline for one address; each gets an equal share of the
/// connect timeout, but never less than this.
const MIN_PER_ADDR_TIMEOUT: Duration = Duration::from_secs(1);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// What the reader saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsEvent {
    /// A text frame (one protocol envelope), at most 2 MiB, or 32 MiB for
    /// `ready` and `auth_ok` (NET-3).
    Text(String),
    /// A ping, pong or other non-text frame: proof of liveness only.
    Activity,
    /// The server closed the connection.
    Closed {
        /// The close code, when the server sent one.
        code: Option<u16>,
    },
}

/// The read half. Keep calling [`WsReader::next`] so pings are answered.
pub struct WsReader {
    stream: SplitStream<Socket>,
    closed: bool,
}

impl std::fmt::Debug for WsReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsReader")
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl WsReader {
    /// The next event. After [`WsEvent::Closed`] or an error, every call
    /// returns [`TransportError::Closed`].
    ///
    /// # Errors
    ///
    /// [`TransportError::BodyTooLarge`] for an oversized frame, or another
    /// [`TransportError`] when the connection fails.
    pub async fn next(&mut self) -> Result<WsEvent, TransportError> {
        if self.closed {
            return Err(TransportError::Closed);
        }
        let Some(item) = self.stream.next().await else {
            self.closed = true;
            return Ok(WsEvent::Closed { code: None });
        };
        match item {
            // Judged here, so an oversized frame never reaches the queue.
            Ok(Message::Text(text))
                if text.len() > MAX_WS_MESSAGE_BYTES && Envelope::parse(text.as_str()).is_err() =>
            {
                self.closed = true;
                Err(TransportError::BodyTooLarge {
                    cap: MAX_WS_MESSAGE_BYTES as u64,
                })
            }
            Ok(Message::Text(text)) => Ok(WsEvent::Text(text.as_str().to_owned())),
            Ok(Message::Close(frame)) => {
                self.closed = true;
                Ok(WsEvent::Closed {
                    code: frame.map(|f| u16::from(f.code)),
                })
            }
            Ok(_) => Ok(WsEvent::Activity),
            // The peer dropped the connection without a close frame: a plain
            // TCP reset, or over TLS an end of stream without close_notify,
            // which rustls reports as UnexpectedEof (G-069).
            Err(e) if ended_without_close(&e) => {
                self.closed = true;
                Ok(WsEvent::Closed { code: None })
            }
            Err(e) => {
                self.closed = true;
                Err(TransportError::from_ws(&e))
            }
        }
    }
}

fn ended_without_close(err: &tokio_tungstenite::tungstenite::Error) -> bool {
    use tokio_tungstenite::tungstenite::Error as E;
    match err {
        E::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        E::Io(io) => io.kind() == std::io::ErrorKind::UnexpectedEof,
        _ => false,
    }
}

/// The write half.
pub struct WsWriter {
    sink: SplitSink<Socket, Message>,
    poisoned: bool,
}

impl std::fmt::Debug for WsWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsWriter")
            .field("poisoned", &self.poisoned)
            .finish_non_exhaustive()
    }
}

impl WsWriter {
    /// Sends one text frame within [`WS_SEND_TIMEOUT`]. A timeout may cut a
    /// frame in half, so the writer refuses everything after it; drop the
    /// connection and redial.
    ///
    /// # Errors
    ///
    /// [`TransportError::Timeout`]`(WsSend)`, [`TransportError::Closed`],
    /// [`TransportError::BodyTooLarge`] past 2 MiB, or a connection error.
    pub async fn send_text(&mut self, text: String) -> Result<(), TransportError> {
        if text.len() > MAX_WS_MESSAGE_BYTES {
            return Err(TransportError::BodyTooLarge {
                cap: MAX_WS_MESSAGE_BYTES as u64,
            });
        }
        self.send(Message::Text(text.into())).await
    }

    /// Sends a WebSocket protocol ping (liveness, section 4.5).
    ///
    /// # Errors
    ///
    /// As [`WsWriter::send_text`].
    pub async fn ping(&mut self) -> Result<(), TransportError> {
        self.send(Message::Ping(Vec::new().into())).await
    }

    /// Sends a close frame and flushes, within [`WS_CLOSE_TIMEOUT`].
    ///
    /// # Errors
    ///
    /// [`TransportError::Timeout`]`(WsClose)` or a connection error.
    pub async fn close(mut self) -> Result<(), TransportError> {
        if self.poisoned {
            return Err(TransportError::Closed);
        }
        match tokio::time::timeout(WS_CLOSE_TIMEOUT, self.sink.close()).await {
            Err(_) => Err(TransportError::Timeout(Phase::WsClose)),
            Ok(Err(e)) => match TransportError::from_ws(&e) {
                TransportError::Closed => Ok(()),
                other => Err(other),
            },
            Ok(Ok(())) => Ok(()),
        }
    }

    async fn send(&mut self, message: Message) -> Result<(), TransportError> {
        if self.poisoned {
            return Err(TransportError::Closed);
        }
        match tokio::time::timeout(WS_SEND_TIMEOUT, self.sink.send(message)).await {
            Err(_) => {
                self.poisoned = true;
                Err(TransportError::Timeout(Phase::WsSend))
            }
            Ok(Err(e)) => {
                self.poisoned = true;
                Err(TransportError::from_ws(&e))
            }
            Ok(Ok(())) => Ok(()),
        }
    }
}

impl Transport {
    /// Opens the WebSocket (`/api/v1/ws`) through the pinned TLS config:
    /// DNS, TCP connect and the TLS plus upgrade handshake each have a
    /// deadline; frames are capped (see [`WsEvent::Text`]). No proxy (TLS-10).
    ///
    /// # Errors
    ///
    /// [`TransportError::PinRejected`] for an unconfirmed certificate (no
    /// byte of the upgrade request is sent), or another
    /// [`TransportError`].
    pub async fn connect_ws(&self) -> Result<(WsReader, WsWriter), TransportError> {
        let url = self.addr().ws_url()?;
        self.kept.on_dial();
        let options = self.options();
        let tcp = tokio::time::timeout(options.connect_timeout, self.dial())
            .await
            .map_err(|_| TransportError::Timeout(Phase::Connect))??;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_SIGN_IN_BYTES))
            .max_frame_size(Some(MAX_SIGN_IN_BYTES));
        let handshake = tokio_tungstenite::client_async_tls_with_config(
            url.as_str(),
            tcp,
            Some(config),
            Some(Connector::Rustls(self.ws_tls())),
        );
        let (socket, _response) = tokio::time::timeout(options.handshake_timeout, handshake)
            .await
            .map_err(|_| TransportError::Timeout(Phase::Handshake))?
            .map_err(|e| TransportError::from_ws(&e))?;
        let (sink, stream) = socket.split();
        Ok((
            WsReader {
                stream,
                closed: false,
            },
            WsWriter {
                sink,
                poisoned: false,
            },
        ))
    }

    async fn dial(&self) -> Result<TcpStream, TransportError> {
        dial(
            &self.addr().host(),
            self.addr().port(),
            self.options().connect_timeout,
        )
        .await
    }
}

/// Resolves `host` and connects to its addresses in turn (no proxy,
/// TLS-10). The caller bounds the whole step with `connect_timeout`.
pub(crate) async fn dial(
    host: &str,
    port: u16,
    connect_timeout: Duration,
) -> Result<TcpStream, TransportError> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| TransportError::dns_failed())?
        .take(MAX_CONNECT_ADDRS)
        .collect();
    let count = u32::try_from(addrs.len()).unwrap_or(1).max(1);
    let per_addr = (connect_timeout / count).max(MIN_PER_ADDR_TIMEOUT);
    dial_addrs(&addrs, per_addr).await
}

/// Tries each address in order, each with its own deadline, so an
/// unreachable first address cannot use the whole connect budget.
#[expect(clippy::disallowed_methods, reason = "TLS-1: this crate dials")]
async fn dial_addrs(addrs: &[SocketAddr], per_addr: Duration) -> Result<TcpStream, TransportError> {
    let mut last = TransportError::Dns;
    for addr in addrs {
        match tokio::time::timeout(per_addr, TcpStream::connect(*addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(e)) => last = TransportError::connect_failed(Some(e.kind())),
            Err(_) => last = TransportError::Timeout(Phase::Connect),
        }
    }
    Err(last)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unreachable_first_address_does_not_use_the_whole_budget() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let good = listener.local_addr().unwrap();
        // TEST-NET-1 (RFC 5737): never routed, so a connect hangs or fails.
        let unroutable: SocketAddr = "192.0.2.1:9".parse().unwrap();
        let started = std::time::Instant::now();
        let stream = dial_addrs(&[unroutable, good], Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(stream.peer_addr().unwrap(), good);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn every_address_failing_is_an_error() {
        let unroutable: SocketAddr = "192.0.2.1:9".parse().unwrap();
        assert!(
            dial_addrs(&[unroutable], Duration::from_millis(100))
                .await
                .is_err()
        );
        assert!(matches!(
            dial_addrs(&[], Duration::from_millis(100)).await,
            Err(TransportError::Dns)
        ));
    }
}
