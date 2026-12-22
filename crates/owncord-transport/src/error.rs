//! Transport errors (section 6.1) and the error-chain walk that recovers a
//! typed [`PinRejected`] from inside the reqwest, hyper, tokio-rustls and
//! tungstenite wrappers.

use std::error::Error as StdError;
use std::io;
use std::time::Duration;

use owncord_proto::{DecodeError, RestErrorCode};

use crate::addr::AddrError;
use crate::tls::{PendingCert, PinRejected};

/// Most links followed when walking an error chain.
const MAX_CHAIN_DEPTH: usize = 16;

/// Which step ran out of time (NET-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// TCP connect (including DNS).
    Connect,
    /// TLS and WebSocket upgrade.
    Handshake,
    /// A REST request, headers included.
    Request,
    /// Reading a REST body.
    Body,
    /// Sending one WS frame.
    WsSend,
    /// Closing a WS connection.
    WsClose,
}

/// A transport failure. Never carries tokens, bodies or server text.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// The host name did not resolve.
    #[error("the server name could not be resolved")]
    Dns,
    /// The TCP connection failed.
    #[error("could not connect to the server")]
    Connect,
    /// A step ran out of time.
    #[error("timed out ({0:?})")]
    Timeout(Phase),
    /// The certificate is not pinned or changed; the session pauses until
    /// the user decides (TLS-2, TLS-5).
    #[error("the server certificate needs confirmation")]
    PinRejected(PendingCert),
    /// Another TLS failure.
    #[error("secure connection failed")]
    Tls,
    /// A non-success HTTP status, with the API error code when the body had
    /// one.
    #[error("server replied {status}")]
    Http {
        /// HTTP status.
        status: u16,
        /// The `error` code of the body, when known.
        api_code: Option<RestErrorCode>,
    },
    /// The server is full and names the wait before the next try (503 with
    /// `Retry-After` to the WebSocket upgrade).
    #[error("the server is full")]
    Busy {
        /// The wait the server asked for.
        retry_after: Duration,
    },
    /// A web page came where the server never sends one: something in front
    /// of the server answered instead of it.
    #[error("a web page answered instead of the server")]
    WebPage,
    /// A body or frame exceeded its cap (NET-3).
    #[error("reply larger than {cap} bytes")]
    BodyTooLarge {
        /// The cap in bytes.
        cap: u64,
    },
    /// The server answered with a redirect, which is never followed (TLS-9).
    #[error("the server redirected")]
    Redirect,
    /// A URL resolved outside the server's origin (TLS-8).
    #[error("refused a URL outside the server")]
    ForeignOrigin,
    /// The proxy failed (reserved for the proxy setting, TLS-10).
    #[error("proxy failure")]
    Proxy,
    /// Any other I/O failure.
    #[error("connection error ({0:?})")]
    Io(io::ErrorKind),
    /// The reply did not decode.
    #[error(transparent)]
    Decode(#[from] DecodeError),
    /// The address was refused.
    #[error(transparent)]
    Address(#[from] AddrError),
    /// The WebSocket is closed or its writer gave up after a timeout.
    #[error("the connection is closed")]
    Closed,
}

impl TransportError {
    /// Classifies a reqwest error; `phase` names what was running.
    pub(crate) fn from_reqwest(err: &reqwest::Error, phase: Phase) -> Self {
        if let Some(pending) = find_pin_rejection(err) {
            return Self::PinRejected(pending);
        }
        if err.is_timeout() {
            return Self::Timeout(if err.is_connect() {
                Phase::Connect
            } else {
                phase
            });
        }
        if err.is_redirect() {
            return Self::Redirect;
        }
        if err.is_dns() {
            return Self::Dns;
        }
        if chain_has_tls_error(err) {
            return Self::Tls;
        }
        if err.is_connect() {
            return Self::Connect;
        }
        Self::Io(find_io_kind(err).unwrap_or(io::ErrorKind::Other))
    }

    /// Classifies a TLS-or-I/O error from a manual handshake.
    pub(crate) fn from_io(err: &io::Error) -> Self {
        if let Some(pending) = find_pin_rejection(err) {
            return Self::PinRejected(pending);
        }
        if chain_has_tls_error(err) {
            return Self::Tls;
        }
        Self::Io(err.kind())
    }

    /// Classifies a tungstenite error.
    pub(crate) fn from_ws(err: &tokio_tungstenite::tungstenite::Error) -> Self {
        use tokio_tungstenite::tungstenite::Error as E;
        if let Some(pending) = find_pin_rejection(err) {
            return Self::PinRejected(pending);
        }
        match err {
            E::ConnectionClosed | E::AlreadyClosed => Self::Closed,
            E::Capacity(_) => Self::BodyTooLarge {
                cap: owncord_proto::MAX_SIGN_IN_BYTES as u64,
            },
            E::Http(resp) => {
                let status = resp.status().as_u16();
                if resp.status().is_redirection() {
                    Self::Redirect
                } else if let Some(retry_after) = (status == 503)
                    .then(|| retry_after(resp.headers()))
                    .flatten()
                {
                    Self::Busy { retry_after }
                } else {
                    Self::Http {
                        status,
                        api_code: None,
                    }
                }
            }
            E::Io(io) => Self::from_io(io),
            E::Tls(_) => Self::Tls,
            _ if chain_has_tls_error(err) => Self::Tls,
            _ => Self::Io(io::ErrorKind::InvalidData),
        }
    }
}

/// `Retry-After` in whole seconds (the server never sends a date).
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let secs = headers.get("retry-after")?.to_str().ok()?.trim();
    secs.parse().ok().map(Duration::from_secs)
}

/// The next link: `io::Error::source` skips the wrapped error, so read it
/// through `get_ref` instead.
fn next_link<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a (dyn StdError + 'static)> {
    if let Some(inner) = err.downcast_ref::<io::Error>().and_then(io::Error::get_ref) {
        return Some(inner);
    }
    err.source()
}

/// The first `f(link)` that is `Some`, walking at most
/// [`MAX_CHAIN_DEPTH`] links.
fn find_in_chain<T>(
    err: &(dyn StdError + 'static),
    mut f: impl FnMut(&(dyn StdError + 'static)) -> Option<T>,
) -> Option<T> {
    let mut current = Some(err);
    for _ in 0..MAX_CHAIN_DEPTH {
        let link = current?;
        if let Some(found) = f(link) {
            return Some(found);
        }
        current = next_link(link);
    }
    None
}

/// Finds a [`PinRejected`] raised by the verifier. `rustls::Error` has no
/// `source()`, so the payload is read from its `Other` variant.
pub(crate) fn find_pin_rejection(err: &(dyn StdError + 'static)) -> Option<PendingCert> {
    find_in_chain(err, |e| {
        if let Some(rejected) = e.downcast_ref::<PinRejected>() {
            return Some(rejected.0.clone());
        }
        match e.downcast_ref::<rustls::Error>()? {
            rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other))
            | rustls::Error::Other(other) => {
                other.0.downcast_ref::<PinRejected>().map(|r| r.0.clone())
            }
            _ => None,
        }
    })
}

fn chain_has_tls_error(err: &(dyn StdError + 'static)) -> bool {
    find_in_chain(err, |e| e.downcast_ref::<rustls::Error>().map(|_| ())).is_some()
}

fn find_io_kind(err: &(dyn StdError + 'static)) -> Option<io::ErrorKind> {
    find_in_chain(err, |e| e.downcast_ref::<io::Error>().map(io::Error::kind))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::addr::{AddrPolicy, ServerAddr};

    fn pending() -> PendingCert {
        let addr = ServerAddr::parse("chat.example.org", AddrPolicy::default()).unwrap();
        crate::tls::test_pending(addr.key())
    }

    #[test]
    fn rejection_is_found_through_io_and_rustls_wrappers() {
        let p = pending();
        let tls = rustls::Error::InvalidCertificate(rustls::CertificateError::Other(
            rustls::OtherError(Arc::new(PinRejected(p.clone()))),
        ));
        let io = io::Error::new(io::ErrorKind::InvalidData, tls);
        let outer = io::Error::other(io);
        assert_eq!(find_pin_rejection(&outer), Some(p));
        assert!(matches!(
            TransportError::from_io(&outer),
            TransportError::PinRejected(_)
        ));
    }

    #[test]
    fn other_tls_errors_are_tls_not_pins() {
        let io = io::Error::new(
            io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::Expired),
        );
        assert!(find_pin_rejection(&io).is_none());
        assert!(matches!(TransportError::from_io(&io), TransportError::Tls));
        let plain = io::Error::from(io::ErrorKind::ConnectionReset);
        assert!(matches!(
            TransportError::from_io(&plain),
            TransportError::Io(io::ErrorKind::ConnectionReset)
        ));
    }
}
