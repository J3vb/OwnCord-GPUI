//! Transport errors (section 6.1) and the error-chain walk that recovers a
//! typed [`PinRejected`] from inside the reqwest, hyper, tokio-rustls and
//! tungstenite wrappers.

use std::error::Error as StdError;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::time::Duration;

use owncord_proto::{DecodeError, RestErrorCode};

use crate::addr::AddrError;
use crate::pins::{PendingCert, PinRejected};
use crate::transport::rest::is_filter_page;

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

/// Why a server gave no answer of its own, as far as this side can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unreached {
    /// This device has no network.
    Offline,
    /// Nothing answered at the address: the server is down, or something on
    /// the way blocks it.
    Down,
    /// A step ran out of time.
    Slow,
    /// Something in front of the server answered with a web page, such as a
    /// security filter that wants a check only a browser can do.
    Filtered,
}

/// A transport failure. Never carries tokens, bodies or server text.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// This device has no network, so nothing was sent.
    #[error("this device is offline")]
    Offline,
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
    #[error("a web page answered instead of the server ({status})")]
    WebPage {
        /// HTTP status of the page.
        status: u16,
    },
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

/// What the server said when it refused a sign-in call, as sent: show it
/// only after sanitising. `Debug` gives sizes only (LOG-3).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Refusal {
    /// The refusal's text; empty when the server sent none.
    pub message: String,
    /// With a ban: where the owner takes appeals, when they set it.
    pub appeal_contact: Option<String>,
    /// How long the server asks to wait before the next try.
    pub retry_after: Option<Duration>,
}

impl std::fmt::Debug for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refusal")
            .field("message_len", &self.message.len())
            .field(
                "appeal_contact_len",
                &self.appeal_contact.as_ref().map(String::len),
            )
            .field("retry_after", &self.retry_after)
            .finish()
    }
}

/// A failed sign-in, registration or recovery call. Apart from
/// [`TransportError`], which never carries server text: these calls are the
/// ones whose refusal the user has to read (a ban, an account waiting for
/// approval, a password the server finds too weak).
#[derive(Debug, thiserror::Error)]
#[error("sign-in failed: {error}")]
pub struct SignInError {
    /// Why the call failed.
    #[source]
    pub error: TransportError,
    /// What the server said; empty when it did not answer. Boxed to keep the
    /// error small next to what callers return with it.
    pub refusal: Box<Refusal>,
}

impl From<TransportError> for SignInError {
    fn from(error: TransportError) -> Self {
        Self {
            error,
            refusal: Box::default(),
        }
    }
}

impl AsRef<TransportError> for SignInError {
    fn as_ref(&self) -> &TransportError {
        &self.error
    }
}

impl From<DecodeError> for SignInError {
    fn from(error: DecodeError) -> Self {
        TransportError::from(error).into()
    }
}

impl TransportError {
    /// Whether the server may have carried out the request although no
    /// usable answer came back. `false` when nothing can have reached it, or
    /// when it answered with a refusal. A server error counts as `true`: a
    /// proxy may have given up waiting, or the server failed after the change.
    /// So does a request timeout (408).
    #[must_use]
    pub fn may_have_been_carried_out(&self) -> bool {
        match self {
            Self::Http { status, api_code } => {
                (*status >= 500 || *status == 408)
                    && *api_code != Some(RestErrorCode::RecoveredSignInRequired)
            }
            Self::Offline
            | Self::Dns
            | Self::Connect
            | Self::Timeout(Phase::Connect | Phase::Handshake)
            | Self::PinRejected(_)
            | Self::Tls
            | Self::Redirect
            | Self::ForeignOrigin
            | Self::Proxy
            | Self::Busy { .. }
            | Self::Address(_) => false,
            // A page that refuses came instead of the request's answer.
            Self::WebPage { status } => *status < 300,
            Self::Timeout(_)
            | Self::BodyTooLarge { .. }
            | Self::Io(_)
            | Self::Decode(_)
            | Self::Closed => true,
        }
    }

    /// Why the server itself did not answer; `None` when it did, or when the
    /// connection was refused on this side.
    #[must_use]
    pub fn unreached(&self) -> Option<Unreached> {
        match self {
            Self::Offline => Some(Unreached::Offline),
            Self::Timeout(_) => Some(Unreached::Slow),
            Self::WebPage { .. } => Some(Unreached::Filtered),
            Self::Dns | Self::Connect | Self::Tls | Self::Proxy | Self::Io(_) | Self::Closed => {
                Some(Unreached::Down)
            }
            // A proxy whose server is not there.
            Self::Http {
                status: 502..=504,
                api_code: None,
            } => Some(Unreached::Down),
            Self::PinRejected(_)
            | Self::Http { .. }
            | Self::Busy { .. }
            | Self::BodyTooLarge { .. }
            | Self::Redirect
            | Self::ForeignOrigin
            | Self::Decode(_)
            | Self::Address(_) => None,
        }
    }

    /// The host name did not resolve: without a network no name does.
    pub(crate) fn dns_failed() -> Self {
        if no_route() { Self::Offline } else { Self::Dns }
    }

    /// No TCP connection, for the reason `kind`. A computer that answers
    /// "refused", or one on the same network that is off, says nothing about
    /// this device.
    pub(crate) fn connect_failed(kind: Option<io::ErrorKind>) -> Self {
        let no_network = matches!(
            kind,
            Some(io::ErrorKind::NetworkUnreachable | io::ErrorKind::NetworkDown)
        );
        if no_network && no_route() {
            Self::Offline
        } else {
            Self::Connect
        }
    }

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
            return Self::dns_failed();
        }
        if err.is_connect() {
            return if chain_has_tls_error(err) {
                Self::Tls
            } else {
                Self::connect_failed(find_io_kind(err))
            };
        }
        // After the handshake a TLS failure is a broken connection like any
        // other: the request may have arrived.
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
                } else if is_filter_page(status, resp.headers()) {
                    Self::WebPage { status }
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

/// Whether the system knows no way out of this device. Connecting a UDP
/// socket only looks up the route; nothing is sent (the addresses are the
/// documentation ranges of RFC 5737 and RFC 3849).
#[expect(clippy::disallowed_methods, reason = "TLS-1: nothing is sent")]
fn no_route() -> bool {
    let routed = |from: IpAddr, to: IpAddr| {
        UdpSocket::bind((from, 0)).is_ok_and(|socket| socket.connect((to, 9)).is_ok())
    };
    let v4 = (Ipv4Addr::UNSPECIFIED, Ipv4Addr::new(192, 0, 2, 1));
    let v6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);
    !routed(v4.0.into(), v4.1.into()) && !routed(Ipv6Addr::UNSPECIFIED.into(), v6.into())
}

/// `Retry-After` in whole seconds (the server never sends a date), at most an
/// hour.
pub(crate) fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let secs = headers.get("retry-after")?.to_str().ok()?.trim();
    let secs: u64 = secs.parse().ok()?;
    Some(Duration::from_secs(secs.min(3600)))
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
        crate::pins::test_pending(addr.key())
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
    fn a_lost_answer_is_told_apart_from_a_request_never_sent() {
        for sent in [
            TransportError::Timeout(Phase::Request),
            TransportError::Timeout(Phase::Body),
            TransportError::Io(io::ErrorKind::ConnectionReset),
            TransportError::Http {
                status: 504,
                api_code: None,
            },
            TransportError::Http {
                status: 408,
                api_code: None,
            },
            TransportError::Http {
                status: 500,
                api_code: Some(RestErrorCode::InternalError),
            },
        ] {
            assert!(sent.may_have_been_carried_out(), "{sent:?}");
        }
        for not in [
            TransportError::Dns,
            TransportError::Connect,
            TransportError::Tls,
            TransportError::Timeout(Phase::Connect),
            TransportError::PinRejected(pending()),
            TransportError::Http {
                status: 400,
                api_code: None,
            },
            TransportError::Http {
                status: 500,
                api_code: Some(RestErrorCode::RecoveredSignInRequired),
            },
        ] {
            assert!(!not.may_have_been_carried_out(), "{not:?}");
        }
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

    /// A server does not make the app wait for longer than an hour.
    #[test]
    fn a_wait_is_an_hour_at_most() {
        let wait = |text: &str| {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert("retry-after", text.parse().unwrap());
            retry_after(&headers).map(|w| w.as_secs())
        };
        assert_eq!(wait(" 7 "), Some(7));
        assert_eq!(wait("18446744073709551615"), Some(3600));
        for no in [
            "",
            "-1",
            "18446744073709551616",
            "Wed, 21 Oct 2015 07:28:00 GMT",
        ] {
            assert_eq!(wait(no), None, "{no}");
        }
    }

    /// Edge case: only a missing network of this device is "offline"; a
    /// computer that refuses or does not answer is not, network or none.
    #[test]
    fn a_silent_server_is_not_an_offline_device() {
        for kind in [
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::HostUnreachable,
        ] {
            let e = TransportError::connect_failed(Some(kind));
            assert_eq!(e.unreached(), Some(Unreached::Down), "{kind}");
        }
        let slow = TransportError::Timeout(Phase::Handshake);
        assert_eq!(slow.unreached(), Some(Unreached::Slow));
        let e = TransportError::connect_failed(Some(io::ErrorKind::NetworkUnreachable));
        let offline = matches!(e, TransportError::Offline);
        assert_eq!(offline, no_route(), "{e:?}");
        assert!(!TransportError::Offline.may_have_been_carried_out());
    }
}
