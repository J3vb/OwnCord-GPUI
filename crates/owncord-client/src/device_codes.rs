//! Signing a device in with a QR code. A signed-in device and a new one
//! share a short-lived request on the server: one shows its code, the other
//! scans it, the new one shows a two-digit number and gets its session once
//! that number was typed on the signed-in one.
//!
//! - [`sign_in`]: this device is the new one. A PC shows a code that a
//!   signed-in phone scans; the app on a phone scans the code of a signed-in
//!   PC.
//! - [`add_phone`]: this device is signed in. A PC shows a code that a new
//!   phone scans; the app on a phone scans the code of a new PC.
//! - [`scan`]: what a scanned text is.

pub mod add_phone;
pub mod scan;
pub mod sign_in;

use std::time::Duration;

use owncord_transport::{ServerAddr, TransportError};
use secrecy::{ExposeSecret as _, SecretString};
use url::Position;
use url::form_urlencoded::Serializer;

/// How often the server is asked how a request stands.
pub const POLL_EVERY: Duration = Duration::from_secs(2);
/// The longest wait a server may ask for in between.
const MAX_POLL_WAIT: Duration = Duration::from_secs(30);
/// How long the two devices have after the scan, the last answer included.
const AFTER_SCAN: Duration = Duration::from_secs(4 * 60);

const HEX_DIGITS_OF_CERT: usize = 64;

/// What a QR code holds. Reading it is half of a sign-in, so `Debug` hides
/// it.
#[derive(Clone, PartialEq, Eq)]
pub struct QrText(String);

impl QrText {
    /// The text to draw.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The code a signed-in phone scans to sign this PC in at `host`.
    fn to_sign_in(host: &str, code: &SecretString) -> Self {
        Self(link("ok", host, code, None))
    }

    /// The code a new phone scans to be signed in at `host`, whose
    /// certificate is the one with fingerprint `cert`.
    fn to_add(host: &str, code: &SecretString, cert: Option<&str>) -> Self {
        Self(link("add", host, code, cert))
    }

    /// A text for tests of the screens.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn for_test(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl std::fmt::Debug for QrText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QrText([redacted])")
    }
}

/// The text as the phone app reads it (`parseSignInCode` in J3vb/OwnCord
/// `Client/src/features/device-sign-in/signInCode.ts`).
fn link(kind: &str, host: &str, code: &SecretString, cert: Option<&str>) -> String {
    let mut query = Serializer::new(String::new());
    query.append_pair("v", "1").append_pair("h", host);
    query.append_pair("c", code.expose_secret());
    if let Some(cert) = cert {
        query.append_pair("fp", cert);
    }
    format!("owncord-signin:{kind}?{}", query.finish())
}

/// The server as the phone is to reach it: `host`, with its port when that
/// is not the usual one.
fn host_of(addr: &ServerAddr) -> String {
    addr.origin()[Position::BeforeHost..Position::AfterPort].to_owned()
}

/// A pinned fingerprint as the code names it: 64 hex digits.
pub(crate) fn cert_in_code(fingerprint: &str) -> Option<String> {
    let hex = fingerprint.replace(':', "").to_ascii_lowercase();
    let ok = hex.len() == HEX_DIGITS_OF_CERT && hex.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then_some(hex)
}

/// What a failed question about a request means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// The server does not know the request (any more).
    Gone,
    /// The server turned it down.
    Refused,
    /// It says nothing about the request (a dropped connection, a busy
    /// server): ask again.
    Again,
    /// No use asking again.
    Broken,
}

fn failure_of(e: &TransportError) -> Failure {
    match e {
        TransportError::Http { status: 404, .. } => Failure::Gone,
        TransportError::Http {
            status: 400 | 401 | 403,
            ..
        } => Failure::Refused,
        TransportError::Http { .. } | TransportError::Busy { .. } => Failure::Again,
        e if e.unreached().is_some() => Failure::Again,
        _ => Failure::Broken,
    }
}

/// The wait before the next question, when the server `asked` for one.
fn wait_for(asked: Option<Duration>) -> Duration {
    asked.unwrap_or_default().clamp(POLL_EVERY, MAX_POLL_WAIT)
}

#[cfg(test)]
mod tests {
    use owncord_transport::AddrPolicy;

    use super::*;

    fn addr(typed: &str) -> ServerAddr {
        ServerAddr::parse(typed, AddrPolicy::default()).unwrap()
    }

    #[test]
    fn a_code_reads_as_the_phone_app_expects_it() {
        let code = SecretString::from("Ab-9_x");
        assert_eq!(
            QrText::to_sign_in(&host_of(&addr("Chat.Example.com:8443")), &code).as_str(),
            "owncord-signin:ok?v=1&h=chat.example.com%3A8443&c=Ab-9_x"
        );
        assert_eq!(
            QrText::to_add("chat.example.com", &code, Some("ab")).as_str(),
            "owncord-signin:add?v=1&h=chat.example.com&c=Ab-9_x&fp=ab"
        );
        assert_eq!(
            format!("{:?}", QrText::to_add("h", &code, None)),
            "QrText([redacted])"
        );
    }

    #[test]
    fn the_host_keeps_what_the_phone_needs_to_reach_it() {
        for (typed, host) in [
            ("https://chat.example.com:443/", "chat.example.com"),
            ("[2001:db8::7]:8443", "[2001:db8::7]:8443"),
            ("192.0.2.4", "192.0.2.4"),
        ] {
            assert_eq!(host_of(&addr(typed)), host);
        }
    }

    #[test]
    fn a_pin_becomes_sixty_four_hex_digits() {
        let pin = vec!["0A"; 32].join(":");
        assert_eq!(cert_in_code(&pin), Some("0a".repeat(32)));
        assert_eq!(cert_in_code("0a:0b"), None);
        assert_eq!(cert_in_code(&"zz".repeat(32)), None);
    }

    #[test]
    fn a_failure_ends_the_request_only_when_it_is_about_the_request() {
        let http = |status| TransportError::Http {
            status,
            api_code: None,
        };
        for (e, want) in [
            (http(404), Failure::Gone),
            (http(400), Failure::Refused),
            (http(401), Failure::Refused),
            (http(403), Failure::Refused),
            (http(429), Failure::Again),
            (http(500), Failure::Again),
            (http(503), Failure::Again),
            (TransportError::Connect, Failure::Again),
            (TransportError::Closed, Failure::Again),
            (TransportError::Redirect, Failure::Broken),
            (TransportError::BodyTooLarge { cap: 1 }, Failure::Broken),
        ] {
            assert_eq!(failure_of(&e), want, "{e:?}");
        }
        assert_eq!(wait_for(None), POLL_EVERY);
        assert_eq!(wait_for(Some(Duration::from_secs(9))).as_secs(), 9);
        assert_eq!(wait_for(Some(Duration::from_secs(900))), MAX_POLL_WAIT);
    }
}
