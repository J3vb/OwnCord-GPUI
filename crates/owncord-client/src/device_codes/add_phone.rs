//! This signed-in device adds another one to its account. A PC shows a code
//! after the password, and the phone that scans it shows a number; the app on
//! a phone scans the code a new PC shows, and that PC shows the number. The
//! server signs the new device in once that number was typed here.

use std::time::Duration;

use owncord_proto::payloads::{
    DeviceCodeAdded, DeviceCodeApproval, DeviceCodeRequest, DeviceCodeScan, DeviceCodeStatus,
    PasswordRequest,
};
use owncord_transport::{RestCalls, TransportError, read_reply};
use secrecy::SecretString;
use tokio::time::Instant;

use super::scan::ScannedCode;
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
    /// It comes from the same address as this device. A server that does not
    /// say counts as no.
    pub same_address: bool,
}

impl std::fmt::Debug for PhoneSeen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneSeen([redacted])")
    }
}

/// Why a scanned code led nowhere.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScanError {
    /// It is over or used.
    #[error("the code is over")]
    Over,
    /// It is for the server `theirs`, and this device is signed in to
    /// `mine`.
    #[error("the code is for another server")]
    OtherServer {
        /// The server of the code.
        theirs: String,
        /// The server of this account.
        mine: String,
    },
    /// The server turned it down.
    #[error("the code was refused")]
    Refused,
    /// No usable answer: it may be scanned again.
    #[error("the code could not be checked")]
    Failed,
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
    /// Takes the code a new PC shows: the request, and the device that asks.
    fn scan(
        &self,
        code: ScannedCode,
    ) -> BoxFuture<'_, Result<(PhoneRequestId, PhoneSeen), ScanError>>;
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
#[derive(Debug)]
pub struct AddPhone {
    calls: RestCalls,
}

fn decoded<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, AddPhoneError> {
    read_reply("device code", body).map_err(|_| AddPhoneError::Failed)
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

/// The device behind a request.
fn seen_in(request: DeviceCodeRequest) -> PhoneSeen {
    PhoneSeen {
        device: request.device,
        ip: request.ip,
        same_address: request.same_address,
    }
}

/// What a listing says; `None` while nobody scanned the code.
fn news_of(request: DeviceCodeRequest) -> Result<Option<PhoneNews>, AddPhoneError> {
    Ok(Some(match request.status {
        DeviceCodeStatus::Waiting => return Ok(None),
        DeviceCodeStatus::Confirm => PhoneNews::Scanned(seen_in(request)),
        DeviceCodeStatus::Approved => PhoneNews::Approved,
        DeviceCodeStatus::Done => PhoneNews::SignedIn,
        DeviceCodeStatus::Refused => return Err(AddPhoneError::Refused),
    }))
}

impl AddPhone {
    /// The calls of the account `calls` are signed in to.
    #[must_use]
    pub fn new(calls: RestCalls) -> Self {
        Self { calls }
    }

    async fn take_scanned(
        &self,
        code: ScannedCode,
    ) -> Result<(PhoneRequestId, PhoneSeen), ScanError> {
        let addr = self.calls.transport().addr();
        let asked = DeviceCodeScan {
            code: code.code.clone(),
        };
        let answer = self.calls.post(format!("{CODES}/scan"), asked, None).await;
        let body = answer.map_err(|e| match failure_of(&e) {
            Failure::Gone if code.is_for(addr) => ScanError::Over,
            Failure::Gone => ScanError::OtherServer {
                theirs: code.host.clone(),
                mine: host_of(addr),
            },
            Failure::Refused => ScanError::Refused,
            Failure::Again | Failure::Broken => ScanError::Failed,
        })?;
        let request: DeviceCodeRequest = decoded(&body).map_err(|_| ScanError::Failed)?;
        let id = PhoneRequestId::new(&request.id).ok_or(ScanError::Failed)?;
        Ok((id, seen_in(request)))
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
            let answer = self.calls.get(&path, None).await;
            let e = match answer {
                Ok(body) => {
                    let request = decoded(&body)?;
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
        let addr = self.calls.transport().addr();
        let host = addr.host();
        let loopback = host.eq_ignore_ascii_case("localhost")
            || (host.parse::<std::net::IpAddr>()).is_ok_and(|ip| ip.is_loopback());
        loopback.then(|| host_of(addr))
    }

    fn supported(&self) -> BoxFuture<'_, Result<bool, AddPhoneError>> {
        Box::pin(async move {
            let info = self.calls.transport().server_info().await;
            Ok(info.map_err(|_| AddPhoneError::Failed)?.qr_sign_in)
        })
    }

    fn open(&self, password: SecretString) -> BoxFuture<'_, Result<PhoneCode, AddPhoneError>> {
        Box::pin(async move {
            let asked = PasswordRequest { password };
            let body = self.calls.post(CODES, asked, None).await;
            let body = body.map_err(|e| not_opened(&e))?;
            let added: DeviceCodeAdded = decoded(&body)?;
            let id = PhoneRequestId::new(&added.id).ok_or(AddPhoneError::Failed)?;
            let cert = self.calls.transport().trusted_cert();
            let cert = cert.as_deref().and_then(cert_in_code);
            let host = host_of(self.calls.transport().addr());
            Ok(PhoneCode {
                id,
                text: QrText::to_add(&host, &added.code, cert.as_deref()),
                lasts: Duration::from_secs(added.expires_in.into()),
            })
        })
    }

    fn scan(
        &self,
        code: ScannedCode,
    ) -> BoxFuture<'_, Result<(PhoneRequestId, PhoneSeen), ScanError>> {
        Box::pin(self.take_scanned(code))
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
            let approval = DeviceCodeApproval { number };
            let done = self.calls.post(path, approval, None).await;
            done.map(drop).map_err(|e| not_approved(&e))
        })
    }

    fn cancel(&self, id: PhoneRequestId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // It runs out by itself when this does not arrive.
            if let Err(e) = self.calls.delete(id.path(), None).await {
                tracing::debug!(error = %e, "a phone's code was not cancelled");
            }
        })
    }
}
