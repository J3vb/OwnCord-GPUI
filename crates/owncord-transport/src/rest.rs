//! The connection factory and its REST client (TLS-1, TLS-8..11, NET-3,
//! NET-7).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use owncord_proto::payloads::{
    LoginOutcome, LoginReply, LoginRequest, RestError, VerifyTotpRequest,
};
use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use rustls::ClientConfig;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use url::Url;

use crate::addr::ServerAddr;
use crate::error::{Phase, TransportError};
use crate::provider::install_crypto_provider;
use crate::tls::{PinStore, pinned_config};

/// Default cap for a REST reply body (NET-3).
pub const DEFAULT_MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// Cap for an error body read only for its `error` code.
pub(crate) const MAX_ERROR_BODY_BYTES: u64 = 64 * 1024;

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
    options: TransportOptions,
    /// Set once extension media paths proved not to reach the server
    /// (`media.rs`); shared by clones.
    media_suffix_stopped: Arc<AtomicBool>,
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
            .user_agent(concat!("owncord-native/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| TransportError::Tls)?;
        Ok(Self {
            addr,
            http,
            ws_tls: Arc::new(ws_tls),
            options,
            media_suffix_stopped: Arc::new(AtomicBool::new(false)),
        })
    }

    /// The server this transport talks to.
    #[must_use]
    pub fn addr(&self) -> &ServerAddr {
        &self.addr
    }

    /// The timeouts and caps in use.
    #[must_use]
    pub fn options(&self) -> TransportOptions {
        self.options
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

    async fn send_json<B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        let url: Url = self.addr.resolve(path)?;
        let bytes = serde_json::to_vec(body)
            .map_err(|_| DecodeError::new(path, DecodeErrorKind::Encode, ""))?;
        let request = self
            .http
            .request(method, url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(bytes);
        self.execute(request, bearer, cap).await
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
    /// Any [`TransportError`]; a reply with neither a token nor a TOTP
    /// challenge is [`TransportError::Decode`].
    pub async fn login(&self, request: &LoginRequest) -> Result<LoginOutcome, TransportError> {
        let body = self
            .post_json(
                "/api/v1/auth/login",
                request,
                None,
                Some(MAX_ERROR_BODY_BYTES),
            )
            .await?;
        login_outcome(&body)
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
    ) -> Result<LoginOutcome, TransportError> {
        let body = self
            .post_json(
                "/api/v1/auth/verify-totp",
                request,
                Some(partial_token),
                Some(MAX_ERROR_BODY_BYTES),
            )
            .await?;
        login_outcome(&body)
    }

    async fn execute(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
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
            return Err(TransportError::Redirect);
        }
        if !status.is_success() {
            let api_code = read_capped(&mut response, MAX_ERROR_BODY_BYTES)
                .await
                .ok()
                .and_then(|body| std::str::from_utf8(&body).ok().map(str::to_owned))
                .and_then(|text| decode_json::<RestError>("rest error", &text).ok())
                .and_then(|e| e.code());
            return Err(TransportError::Http {
                status: status.as_u16(),
                api_code,
            });
        }
        if is_web_page(response.headers()) {
            return Err(TransportError::WebPage);
        }
        read_capped(&mut response, cap.unwrap_or(self.options.max_body_bytes)).await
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

fn login_outcome(body: &[u8]) -> Result<LoginOutcome, TransportError> {
    let text = std::str::from_utf8(body)
        .map_err(|_| DecodeError::new("login reply", DecodeErrorKind::Syntax, ""))?;
    let reply: LoginReply = decode_json("login reply", text)?;
    reply
        .into_outcome()
        .ok_or_else(|| DecodeError::new("login reply", DecodeErrorKind::Shape, "").into())
}
