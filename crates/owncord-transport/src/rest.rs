//! The connection factory and its REST client (TLS-1, TLS-8..11, NET-3,
//! NET-7).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use owncord_proto::payloads::{
    LoginOutcome, LoginReply, LoginRequest, RecoverRequest, RegisterOutcome, RegisterReply,
    RegisterRequest, RestError, RestUser, ServerInfo, VerifyTotpRequest,
};
use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use rustls::ClientConfig;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use tokio::sync::{Notify, watch};
use url::Url;

use crate::addr::ServerAddr;
use crate::error::{Phase, Refusal, SignInError, TransportError};
use crate::provider::install_crypto_provider;
use crate::tls::{PinStore, pinned_config};

/// Default cap for a REST reply body (NET-3).
pub const DEFAULT_MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// Cap for an error body read only for its `error` code.
pub(crate) const MAX_ERROR_BODY_BYTES: u64 = 64 * 1024;
/// The server caps its icon at this.
const MAX_ICON_BYTES: u64 = 64 * 1024;

/// How the server and its device lists name this client. The product token is
/// the current client's, which those lists show as the desktop app.
const USER_AGENT: &str = concat!("OwnCord-Client/", env!("CARGO_PKG_VERSION"), " (native)");

/// Timeouts and caps for one server's connections (NET-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportOptions {
    /// TCP connect, DNS included.
    pub connect_timeout: Duration,
    /// One REST call, body included.
    pub request_timeout: Duration,
    /// TLS plus WebSocket upgrade.
    pub handshake_timeout: Duration,
    /// REST reply cap unless a call names its own.
    pub max_body_bytes: u64,
    /// An upload that moves no byte for this long is given up.
    pub upload_stall: Duration,
}

impl Default for TransportOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(15),
            handshake_timeout: Duration::from_secs(10),
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            upload_stall: Duration::from_secs(30),
        }
    }
}

/// Builds every connection to one server (TLS-1): REST through a pinned
/// reqwest client, and the WebSocket through the same pin store.
#[derive(Clone)]
pub struct Transport {
    addr: ServerAddr,
    http: reqwest::Client,
    ws_tls: Arc<ClientConfig>,
    pins: Arc<PinStore>,
    options: TransportOptions,
    /// Set once extension media paths proved not to reach the server
    /// (`media.rs`); shared by clones.
    media_suffix_stopped: Arc<AtomicBool>,
    /// Whether something in front of the server answers instead of it;
    /// shared by clones.
    filtered: Arc<watch::Sender<bool>>,
    media_filtered: Arc<Notify>,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transport")
            .field("addr", &self.addr)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Transport {
    /// A transport for `addr` that trusts what `pins` holds for its key.
    ///
    /// # Errors
    ///
    /// [`TransportError::Tls`] if the client cannot be built.
    pub fn new(
        addr: ServerAddr,
        pins: Arc<PinStore>,
        options: TransportOptions,
    ) -> Result<Self, TransportError> {
        install_crypto_provider();
        let rest_tls = pinned_config(addr.key(), &pins, &[b"h2", b"http/1.1"])?;
        let ws_tls = pinned_config(addr.key(), &pins, &[b"http/1.1"])?;
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(rest_tls)
            .https_only(addr.is_tls())
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            // TLS-11: no pooled connections, so every REST call does a fresh
            // handshake through the pin verifier; a pin that changed or was
            // forgotten applies to the next call (resumption is off too).
            .pool_max_idle_per_host(0)
            .referer(false)
            .connect_timeout(options.connect_timeout)
            .timeout(options.request_timeout)
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| TransportError::Tls)?;
        Ok(Self {
            addr,
            http,
            ws_tls: Arc::new(ws_tls),
            pins,
            options,
            media_suffix_stopped: Arc::new(AtomicBool::new(false)),
            filtered: Arc::new(watch::Sender::new(false)),
            media_filtered: Arc::default(),
        })
    }

    /// The server this transport talks to.
    #[must_use]
    pub fn addr(&self) -> &ServerAddr {
        &self.addr
    }

    /// The fingerprint of the certificate trusted for this server now.
    #[must_use]
    pub fn trusted_cert(&self) -> Option<String> {
        self.pins.pin(self.addr.key())
    }

    /// The timeouts and caps in use.
    #[must_use]
    pub fn options(&self) -> TransportOptions {
        self.options
    }

    /// Follows whether a web page answers the API's requests instead of the
    /// server, such as a security filter's. It ends with the next reply of the server itself.
    #[must_use]
    pub fn filtered(&self) -> watch::Receiver<bool> {
        self.filtered.subscribe()
    }

    /// Waits until a picture or file was answered with a web page. A filter
    /// may block only those, so [`Transport::filtered`] does not follow from
    /// it: the next request to the API tells.
    pub async fn media_filtered(&self) {
        self.media_filtered.notified().await;
    }

    /// The error for a page with `status` in place of a picture or file.
    pub(crate) fn media_page(&self, status: StatusCode) -> TransportError {
        self.media_filtered.notify_one();
        TransportError::WebPage {
            status: status.as_u16(),
        }
    }

    fn set_filtered(&self, on: bool) {
        self.filtered
            .send_if_modified(|was| std::mem::replace(was, on) != on);
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub(crate) fn media_suffix_stopped(&self) -> &AtomicBool {
        &self.media_suffix_stopped
    }

    pub(crate) fn ws_tls(&self) -> Arc<ClientConfig> {
        Arc::clone(&self.ws_tls)
    }

    /// `GET` a server-relative path; returns the body, at most `cap` bytes
    /// (default [`DEFAULT_MAX_BODY_BYTES`]). The bearer goes only to this
    /// origin (TLS-8).
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn get(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        let url = self.addr.resolve(path)?;
        let request = self.http.get(url);
        self.execute(request, bearer, cap).await
    }

    /// `POST` a JSON body to a server-relative path; returns the reply body.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn post_json<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json(reqwest::Method::POST, path, body, bearer, cap)
            .await
    }

    /// `PATCH` a JSON body to a server-relative path; returns the reply body
    /// (empty for a `204`).
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn patch_json<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json(reqwest::Method::PATCH, path, body, bearer, cap)
            .await
    }

    /// `PUT` a JSON body to a server-relative path; returns the reply body
    /// (empty for a `204`).
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn put_json<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json(reqwest::Method::PUT, path, body, bearer, cap)
            .await
    }

    /// [`Self::post_json`] with its own time limit, for a change the server
    /// takes long over.
    ///
    /// # Errors
    /// As [`Self::post_json`].
    pub async fn post_json_within<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        timeout: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json_within(reqwest::Method::POST, path, body, bearer, timeout)
            .await
    }

    /// [`Self::put_json`] with its own time limit.
    ///
    /// # Errors
    /// As [`Self::put_json`].
    pub async fn put_json_within<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        timeout: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json_within(reqwest::Method::PUT, path, body, bearer, timeout)
            .await
    }

    async fn send_json_within<B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        timeout: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        let request = self.json_request(method, path, body)?.timeout(timeout);
        self.execute(request, bearer, None).await
    }

    async fn send_json<B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        let request = self.json_request(method, path, body)?;
        self.execute(request, bearer, cap).await
    }

    fn json_request<B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
    ) -> Result<reqwest::RequestBuilder, TransportError> {
        let url: Url = self.addr.resolve(path)?;
        let bytes = serde_json::to_vec(body)
            .map_err(|_| DecodeError::new(path, DecodeErrorKind::Encode, ""))?;
        Ok(self
            .http
            .request(method, url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(bytes))
    }

    /// `POST`s a sign-in call, keeping what the server says when it refuses.
    async fn post_sign_in<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
    ) -> Result<Vec<u8>, SignInError> {
        let request = self.json_request(reqwest::Method::POST, path, body)?;
        self.execute_with_refusal(request, bearer, Some(MAX_ERROR_BODY_BYTES))
            .await
    }

    /// `DELETE` a server-relative path; returns the reply body.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn delete(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        let url = self.addr.resolve(path)?;
        let request = self.http.delete(url);
        self.execute(request, bearer, cap).await
    }

    /// `DELETE` with a JSON body (the server asks for the password again);
    /// returns the reply body. `timeout` replaces the usual request timeout
    /// for a call the server takes long over.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn delete_json<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        timeout: Option<Duration>,
    ) -> Result<Vec<u8>, TransportError> {
        let url: Url = self.addr.resolve(path)?;
        let bytes = serde_json::to_vec(body)
            .map_err(|_| DecodeError::new(path, DecodeErrorKind::Encode, ""))?;
        let mut request = self
            .http
            .delete(url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(bytes);
        if let Some(limit) = timeout {
            request = request.timeout(limit);
        }
        self.execute(request, bearer, None).await
    }

    /// `POST /api/v1/auth/login`.
    ///
    /// # Errors
    ///
    /// [`SignInError`], with what the server said when it refused; a reply
    /// with neither a token nor a TOTP challenge is
    /// [`TransportError::Decode`].
    pub async fn login(&self, request: &LoginRequest) -> Result<LoginOutcome, SignInError> {
        let body = self
            .post_sign_in("/api/v1/auth/login", request, None)
            .await?;
        login_outcome(&body)
    }

    /// `POST /api/v1/auth/register`.
    ///
    /// # Errors
    ///
    /// As [`Transport::login`]; a reply with neither a token nor the pending
    /// status is [`TransportError::Decode`].
    pub async fn register(
        &self,
        request: &RegisterRequest,
    ) -> Result<RegisterOutcome, SignInError> {
        let body = self
            .post_sign_in("/api/v1/auth/register", request, None)
            .await?;
        let reply: RegisterReply = decode_json("register reply", utf8("register reply", &body)?)?;
        reply
            .into_outcome()
            .ok_or_else(|| DecodeError::new("register reply", DecodeErrorKind::Shape, "").into())
    }

    /// `POST /api/v1/auth/recover`: sets a new password and signs in
    /// without the second factor.
    ///
    /// # Errors
    ///
    /// As [`Transport::login`].
    pub async fn recover(&self, request: &RecoverRequest) -> Result<LoginOutcome, SignInError> {
        let body = self
            .post_sign_in("/api/v1/auth/recover", request, None)
            .await?;
        login_outcome(&body)
    }

    /// `GET /api/v1/auth/me`: whose session `token` is, while the server
    /// still accepts it.
    ///
    /// # Errors
    ///
    /// As [`Transport::login`].
    pub async fn current_user(&self, token: &SecretString) -> Result<RestUser, SignInError> {
        let url = self.addr.resolve("/api/v1/auth/me")?;
        let request = self.http.get(url);
        let body = self
            .execute_with_refusal(request, Some(token), Some(MAX_ERROR_BODY_BYTES))
            .await?;
        Ok(decode_json("current user", utf8("current user", &body)?)?)
    }

    /// `GET /api/v1/server-info`, sent without a token.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn server_info(&self) -> Result<ServerInfo, TransportError> {
        let body = self
            .get("/api/v1/server-info", None, Some(MAX_ERROR_BODY_BYTES))
            .await?;
        Ok(decode_json("server info", utf8("server info", &body)?)?)
    }

    /// `GET /api/v1/server-icon`: the owner's PNG, at most 64 KiB, sent
    /// without a token. A server without one answers 404.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn server_icon(&self) -> Result<Vec<u8>, TransportError> {
        self.get("/api/v1/server-icon", None, Some(MAX_ICON_BYTES))
            .await
    }

    /// `POST /api/v1/auth/logout`: the server invalidates `token`.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn logout(&self, token: &SecretString) -> Result<(), TransportError> {
        self.post_json(
            "/api/v1/auth/logout",
            &serde_json::Map::new(),
            Some(token),
            Some(MAX_ERROR_BODY_BYTES),
        )
        .await
        .map(drop)
    }

    /// `POST /api/v1/auth/verify-totp` with the partial token as bearer.
    ///
    /// # Errors
    ///
    /// As [`Transport::login`].
    pub async fn verify_totp(
        &self,
        partial_token: &SecretString,
        request: &VerifyTotpRequest,
    ) -> Result<LoginOutcome, SignInError> {
        let body = self
            .post_sign_in("/api/v1/auth/verify-totp", request, Some(partial_token))
            .await?;
        login_outcome(&body)
    }

    async fn execute(
        &self,
        request: reqwest::RequestBuilder,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        self.execute_with_refusal(request, bearer, cap)
            .await
            .map_err(|e| e.error)
    }

    async fn execute_with_refusal(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, SignInError> {
        request = request.header(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(token) = bearer {
            request = request.header(AUTHORIZATION, bearer_value(token)?);
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| TransportError::from_reqwest(&e, Phase::Request))?;
        let status = response.status();
        if status.is_redirection() {
            return Err(TransportError::Redirect.into());
        }
        if is_filter_page(status.as_u16(), response.headers()) {
            self.set_filtered(true);
            let status = status.as_u16();
            return Err(TransportError::WebPage { status }.into());
        }
        if !status.is_success() {
            let retry_after = retry_after(response.headers());
            let said = read_capped(&mut response, MAX_ERROR_BODY_BYTES)
                .await
                .ok()
                .and_then(|body| std::str::from_utf8(&body).ok().map(str::to_owned))
                .and_then(|text| decode_json::<RestError>("rest error", &text).ok());
            if said.is_some() {
                self.set_filtered(false);
            }
            return Err(SignInError {
                error: TransportError::Http {
                    status: status.as_u16(),
                    api_code: said.as_ref().and_then(RestError::code),
                },
                refusal: Box::new(match said {
                    Some(e) => Refusal {
                        message: e.message,
                        appeal_contact: e.appeal_contact,
                        retry_after,
                    },
                    None => Refusal {
                        retry_after,
                        ..Refusal::default()
                    },
                }),
            });
        }
        self.set_filtered(false);
        Ok(read_capped(&mut response, cap.unwrap_or(self.options.max_body_bytes)).await?)
    }
}

/// The `Authorization` value of `token`, kept out of debug output.
pub(crate) fn bearer_value(token: &SecretString) -> Result<HeaderValue, TransportError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose_secret()))
        .map_err(|_| TransportError::Io(std::io::ErrorKind::InvalidInput))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Whether a reply is a web page (the login or block page of a proxy).
pub(crate) fn is_web_page(headers: &HeaderMap) -> bool {
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .unwrap_or_default()
        .trim();
    kind.eq_ignore_ascii_case("text/html") || kind.eq_ignore_ascii_case("application/xhtml+xml")
}

/// Whether a reply is a filter's page (a captcha or a block): a web page
/// with a status such a filter uses. The page of a 502, 503 or 504 is a
/// proxy's, while the server is down or restarting.
pub(crate) fn is_filter_page(status: u16, headers: &HeaderMap) -> bool {
    matches!(status, 200..300 | 403 | 429) && is_web_page(headers)
}

/// Reads a body with `Content-Length` checked first, then a counting read
/// (NET-3).
pub(crate) async fn read_capped(
    response: &mut reqwest::Response,
    cap: u64,
) -> Result<Vec<u8>, TransportError> {
    if response.content_length().is_some_and(|n| n > cap) {
        return Err(TransportError::BodyTooLarge { cap });
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| TransportError::from_reqwest(&e, Phase::Body))?
    {
        let total = u64::try_from(body.len().saturating_add(chunk.len())).unwrap_or(u64::MAX);
        if total > cap {
            return Err(TransportError::BodyTooLarge { cap });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A `Retry-After` header in its seconds form, at most an hour.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let secs: u64 = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(secs.min(3600)))
}

fn utf8<'a>(what: &'static str, body: &'a [u8]) -> Result<&'a str, DecodeError> {
    std::str::from_utf8(body).map_err(|_| DecodeError::new(what, DecodeErrorKind::Syntax, ""))
}

fn login_outcome(body: &[u8]) -> Result<LoginOutcome, SignInError> {
    let reply: LoginReply = decode_json("login reply", utf8("login reply", body)?)?;
    reply
        .into_outcome()
        .ok_or_else(|| DecodeError::new("login reply", DecodeErrorKind::Shape, "").into())
}
