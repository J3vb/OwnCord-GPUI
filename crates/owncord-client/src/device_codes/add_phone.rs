//! This signed-in PC adds a phone to its account: after the password it
//! shows a code, the phone that scans it shows a number, and the server
//! signs the phone in once that number was typed here.

use std::sync::Arc;
use std::time::Duration;

use owncord_proto::decode_json;
use owncord_proto::payloads::{
    DeviceCodeAdded, DeviceCodeApproval, DeviceCodeRequest, DeviceCodeStatus, PasswordRequest,
};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use tokio::time::Instant;

use super::{
    AFTER_SCAN, Failure, MAX_POLL_WAIT, QrText, cert_in_code, failure_of, host_of, wait_for,
};
use crate::account::BoxFuture;

pub use owncord_proto::payloads::is_device_number;

const CODES: &str = "/api/v1/users/me/device-codes";
/// Longest request id taken from a server.
const MAX_ID_BYTES: usize = 128;

/// Why a step of adding a phone failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AddPhoneError {
    /// The password is wrong.
    #[error("wrong password")]
    WrongPassword,
    /// The server is too old for this.
    #[error("the server cannot do this")]
    Unsupported,
    /// Too many tries.
    #[error("too many attempts")]
    RateLimited,
    /// The code or the request is over; a new code needs the password again.
    #[error("the request is over")]
    Over,
    /// The number was wrong, or the request was turned down: it is over too.
    #[error("the request was refused")]
    Refused,
    /// No usable answer: the same step may be tried again.
    #[error("the request failed")]
    Failed,
}

/// A code for a new phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneCode {
    /// Names the request in the calls about it.
    pub id: PhoneRequestId,
    /// What the QR code holds.
    pub text: QrText,
    /// How long it can be scanned.
    pub lasts: Duration,
}

/// The id of a request, checked to be safe in a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneRequestId(String);

impl PhoneRequestId {
    /// The id as the server sent it; `None` when it is no plain word.
    #[must_use]
    pub fn new(id: &str) -> Option<Self> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        let ok = !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(plain);
        ok.then(|| Self(id.to_owned()))
    }

    fn path(&self) -> String {
        format!("{CODES}/{}", self.0)
    }
}

/// What became of the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneNews {
    /// A device scanned it and shows a number.
    Scanned(PhoneSeen),
    /// The number was right; the device collects its sign-in.
    Approved,
    /// The device is signed in.
    SignedIn,
}

impl PhoneNews {
    fn is_like(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// The device that scanned a code, as the server saw it. `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct PhoneSeen {
    /// Its user agent.
    pub device: String,
    /// Its address.
    pub ip: String,
}

impl std::fmt::Debug for PhoneSeen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneSeen([redacted])")
    }
}

/// The calls of adding a phone. [`AddPhone`] is the production
/// implementation; tests use a fake.
pub trait AddPhoneApi: Send + Sync + 'static {
    /// The server's address when only this PC can reach it, so no phone can.
    fn only_here(&self) -> Option<String>;
    /// Whether the server can do this.
    fn supported(&self) -> BoxFuture<'_, Result<bool, AddPhoneError>>;
    /// Asks for a code.
    fn open(&self, password: SecretString) -> BoxFuture<'_, Result<PhoneCode, AddPhoneError>>;
    /// Waits until the request moves on from `since` (`None`: a code nobody
    /// scanned yet). It asks again by itself while the server cannot be
    /// reached, until the request must be over.
    fn news(
        &self,
        id: PhoneRequestId,
        since: Option<PhoneNews>,
    ) -> BoxFuture<'_, Result<PhoneNews, AddPhoneError>>;
    /// Signs the phone in that shows `number`. A wrong number ends the
    /// request.
    fn approve(
        &self,
        id: PhoneRequestId,
        number: String,
    ) -> BoxFuture<'_, Result<(), AddPhoneError>>;
    /// Ends the request. One that is over stays as it is.
    fn cancel(&self, id: PhoneRequestId) -> BoxFuture<'_, ()>;
}

/// The calls over the transport and token of a session.
pub struct AddPhone {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for AddPhone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AddPhone { token: [redacted] }")
    }
}

fn decoded<T: serde::de::DeserializeOwned>(body: &[u8]) -> Option<T> {
    decode_json("device code", std::str::from_utf8(body).ok()?).ok()
}

fn is_rate_limit(e: &TransportError) -> bool {
    matches!(e, TransportError::Http { status: 429, .. })
}

fn not_opened(e: &TransportError) -> AddPhoneError {
    match e {
        TransportError::Http { status: 400, .. } => AddPhoneError::WrongPassword,
        e if is_rate_limit(e) => AddPhoneError::RateLimited,
        e if failure_of(e) == Failure::Gone => AddPhoneError::Unsupported,
        _ => AddPhoneError::Failed,
    }
}

fn not_approved(e: &TransportError) -> AddPhoneError {
    match failure_of(e) {
        Failure::Gone => AddPhoneError::Over,
        Failure::Refused => AddPhoneError::Refused,
        Failure::Again if is_rate_limit(e) => AddPhoneError::RateLimited,
        Failure::Again | Failure::Broken => AddPhoneError::Failed,
    }
}

/// What a listing says; `None` while nobody scanned the code.
fn news_of(request: DeviceCodeRequest) -> Result<Option<PhoneNews>, AddPhoneError> {
    let DeviceCodeRequest { status, device, ip } = request;
    Ok(Some(match status {
        DeviceCodeStatus::Waiting => return Ok(None),
        DeviceCodeStatus::Confirm => PhoneNews::Scanned(PhoneSeen { device, ip }),
        DeviceCodeStatus::Approved => PhoneNews::Approved,
        DeviceCodeStatus::Done => PhoneNews::SignedIn,
        DeviceCodeStatus::Refused => return Err(AddPhoneError::Refused),
    }))
}

impl AddPhone {
    /// The calls of the account `token` signs in.
    #[must_use]
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    async fn wait_for_news(
        &self,
        id: PhoneRequestId,
        since: Option<PhoneNews>,
    ) -> Result<PhoneNews, AddPhoneError> {
        let until = Instant::now() + AFTER_SCAN;
        let path = id.path();
        let mut asked = None;
        loop {
            tokio::time::sleep(wait_for(asked.take())).await;
            if Instant::now() >= until {
                return Err(AddPhoneError::Over);
            }
            let answer = self.transport.get(&path, Some(&self.token), None).await;
            let e = match answer {
                Ok(body) => {
                    let request = decoded(&body).ok_or(AddPhoneError::Failed)?;
                    match news_of(request)? {
                        Some(news) if !since.as_ref().is_some_and(|s| news.is_like(s)) => {
                            return Ok(news);
                        }
                        _ => continue,
                    }
                }
                Err(e) => e,
            };
            match failure_of(&e) {
                Failure::Again => {
                    asked = match e {
                        TransportError::Busy { retry_after } => Some(retry_after),
                        // How long it asks for is not known here.
                        e if is_rate_limit(&e) => Some(MAX_POLL_WAIT),
                        _ => None,
                    }
                }
                Failure::Gone => return Err(AddPhoneError::Over),
                Failure::Refused => return Err(AddPhoneError::Refused),
                Failure::Broken => return Err(AddPhoneError::Failed),
            }
        }
    }
}

impl AddPhoneApi for AddPhone {
    fn only_here(&self) -> Option<String> {
        let addr = self.transport.addr();
        let host = addr.host();
        let loopback = host.eq_ignore_ascii_case("localhost")
            || (host.parse::<std::net::IpAddr>()).is_ok_and(|ip| ip.is_loopback());
        loopback.then(|| host_of(addr))
    }

    fn supported(&self) -> BoxFuture<'_, Result<bool, AddPhoneError>> {
        Box::pin(async move {
            let info = self.transport.server_info().await;
            Ok(info.map_err(|_| AddPhoneError::Failed)?.qr_sign_in)
        })
    }

    fn open(&self, password: SecretString) -> BoxFuture<'_, Result<PhoneCode, AddPhoneError>> {
        Box::pin(async move {
            let body = self
                .transport
                .post_json(
                    CODES,
                    &PasswordRequest { password },
                    Some(&self.token),
                    None,
                )
                .await
                .map_err(|e| not_opened(&e))?;
            let added: DeviceCodeAdded = decoded(&body).ok_or(AddPhoneError::Failed)?;
            let id = PhoneRequestId::new(&added.id).ok_or(AddPhoneError::Failed)?;
            let cert = self.transport.trusted_cert();
            let cert = cert.as_deref().and_then(cert_in_code);
            let host = host_of(self.transport.addr());
            Ok(PhoneCode {
                id,
                text: QrText::to_add(&host, &added.code, cert.as_deref()),
                lasts: Duration::from_secs(added.expires_in.into()),
            })
        })
    }

    fn news(
        &self,
        id: PhoneRequestId,
        since: Option<PhoneNews>,
    ) -> BoxFuture<'_, Result<PhoneNews, AddPhoneError>> {
        Box::pin(self.wait_for_news(id, since))
    }

    fn approve(
        &self,
        id: PhoneRequestId,
        number: String,
    ) -> BoxFuture<'_, Result<(), AddPhoneError>> {
        Box::pin(async move {
            let path = format!("{}/approve", id.path());
            self.transport
                .post_json(
                    &path,
                    &DeviceCodeApproval { number },
                    Some(&self.token),
                    None,
                )
                .await
                .map(drop)
                .map_err(|e| not_approved(&e))
        })
    }

    fn cancel(&self, id: PhoneRequestId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // It runs out by itself when this does not arrive.
            let gone = self
                .transport
                .delete(&id.path(), Some(&self.token), None)
                .await;
            if let Err(e) = gone {
                tracing::debug!(error = %e, "a phone's code was not cancelled");
            }
        })
    }
}
