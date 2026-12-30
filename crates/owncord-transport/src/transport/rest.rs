//! The REST verbs and the one path every reply takes: the bearer, the filter
//! page, what a refusal says, the log line of a failure and the capped read
//! (TLS-8, NET-3).

use std::time::Duration;

use owncord_proto::payloads::RestError;
use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use url::Url;

use super::Transport;
use super::route::Asked;
use crate::error::{Phase, Refusal, SignInError, TransportError, retry_after};
use crate::kept::Reads;

/// Cap for an error body read only for its `error` code.
pub(crate) const MAX_ERROR_BODY_BYTES: u64 = 64 * 1024;
/// The longest a `GET` whose answer keeps coming may take (NET-7): a page of
/// long messages is some megabytes, which a slow line needs longer for than
/// one request timeout.
pub(crate) const READ_LIMIT: Duration = Duration::from_secs(60);

impl Transport {
    /// `GET` a server-relative path; returns the body, at most `cap` bytes.
    /// The request timeout bounds the wait for the answer and for each piece
    /// of it, `READ_LIMIT` the whole.
    /// `cap` defaults to [`DEFAULT_MAX_BODY_BYTES`](crate::DEFAULT_MAX_BODY_BYTES).
    /// The bearer goes only to this origin (TLS-8). It may go over a
    /// connection that other reads share.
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
        self.read(path, bearer, cap).await.map_err(|e| e.error)
    }

    /// [`Self::get`] over a connection of its own, to find out whether the
    /// server can be reached now.
    ///
    /// # Errors
    ///
    /// Any [`TransportError`].
    pub async fn get_alone(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        let url = self.addr.resolve(path)?;
        let limit = READ_LIMIT.max(self.options.request_timeout);
        let request = self.http().get(url).timeout(limit);
        self.execute_with_refusal(request, bearer, cap, Some(self.options.request_timeout))
            .await
            .map_err(|e| e.error)
    }

    /// [`Self::get`], keeping what the server says when it refuses.
    pub(super) async fn read(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, SignInError> {
        let url = self.addr.resolve(path)?;
        let headers = json_headers(bearer)?;
        let step = Some(self.options.request_timeout);
        let asked = Asked::now(&reqwest::Method::GET, &url);
        let answer = self
            .kept
            .read(Reads::Api, &url, &headers, |response| {
                self.reply(response, cap, step)
            })
            .await;
        if let Err(e) = &answer {
            asked.failed(&e.error);
        }
        answer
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

    /// [`Self::patch_json`] with its own time limit.
    ///
    /// # Errors
    /// As [`Self::patch_json`].
    pub async fn patch_json_within<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
        timeout: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        self.send_json_within(reqwest::Method::PATCH, path, body, bearer, timeout)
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
            .http()
            .request(method, url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(bytes))
    }

    /// `POST`s a sign-in call, keeping what the server says when it refuses.
    pub(super) async fn post_sign_in<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&SecretString>,
    ) -> Result<Vec<u8>, SignInError> {
        let request = self.json_request(reqwest::Method::POST, path, body)?;
        self.execute_with_refusal(request, bearer, Some(MAX_ERROR_BODY_BYTES), None)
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
        let request = self.http().delete(url);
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
            .http()
            .delete(url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(bytes);
        if let Some(limit) = timeout {
            request = request.timeout(limit);
        }
        self.execute(request, bearer, None).await
    }

    async fn execute(
        &self,
        request: reqwest::RequestBuilder,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
    ) -> Result<Vec<u8>, TransportError> {
        self.execute_with_refusal(request, bearer, cap, None)
            .await
            .map_err(|e| e.error)
    }

    /// `step` bounds the wait for the answer and for each piece of its body.
    async fn execute_with_refusal(
        &self,
        request: reqwest::RequestBuilder,
        bearer: Option<&SecretString>,
        cap: Option<u64>,
        step: Option<Duration>,
    ) -> Result<Vec<u8>, SignInError> {
        let request = request.headers(json_headers(bearer)?);
        let unsendable = |e| TransportError::from_reqwest(&e, Phase::Request);
        let request = request.build().map_err(unsendable)?;
        let asked = Asked::now(request.method(), request.url());
        let answer = self.answer(request, cap, step).await;
        if let Err(e) = &answer {
            asked.failed(&e.error);
        }
        answer
    }

    async fn answer(
        &self,
        request: reqwest::Request,
        cap: Option<u64>,
        step: Option<Duration>,
    ) -> Result<Vec<u8>, SignInError> {
        let sent = self.http().execute(request);
        let response = within(step, Phase::Request, sent).await?;
        self.reply(response, cap, step).await
    }

    /// The body of `response`, with `step` as the longest wait for a piece.
    async fn reply(
        &self,
        mut response: reqwest::Response,
        cap: Option<u64>,
        step: Option<Duration>,
    ) -> Result<Vec<u8>, SignInError> {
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
        let cap = cap.unwrap_or(self.options.max_body_bytes);
        Ok(read_capped_within(&mut response, cap, step).await?)
    }
}

/// What every call to the API carries.
fn json_headers(bearer: Option<&SecretString>) -> Result<HeaderMap, TransportError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    if let Some(token) = bearer {
        headers.insert(AUTHORIZATION, bearer_value(token)?);
    }
    Ok(headers)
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

/// Runs one part of a request, for at most `step`.
async fn within<T>(
    step: Option<Duration>,
    phase: Phase,
    part: impl Future<Output = Result<T, reqwest::Error>>,
) -> Result<T, TransportError> {
    let done = match step {
        Some(step) => tokio::time::timeout(step, part)
            .await
            .map_err(|_| TransportError::Timeout(phase))?,
        None => part.await,
    };
    done.map_err(|e| TransportError::from_reqwest(&e, phase))
}

/// Reads a body with `Content-Length` checked first, then a counting read
/// (NET-3).
pub(crate) async fn read_capped(
    response: &mut reqwest::Response,
    cap: u64,
) -> Result<Vec<u8>, TransportError> {
    read_capped_within(response, cap, None).await
}

/// [`read_capped`], with `step` as the longest wait for one piece.
async fn read_capped_within(
    response: &mut reqwest::Response,
    cap: u64,
    step: Option<Duration>,
) -> Result<Vec<u8>, TransportError> {
    if response.content_length().is_some_and(|n| n > cap) {
        return Err(TransportError::BodyTooLarge { cap });
    }
    let mut body = Vec::new();
    while let Some(chunk) = within(step, Phase::Body, response.chunk()).await? {
        let total = u64::try_from(body.len().saturating_add(chunk.len())).unwrap_or(u64::MAX);
        if total > cap {
            return Err(TransportError::BodyTooLarge { cap });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
