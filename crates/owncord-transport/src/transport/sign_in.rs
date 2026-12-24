//! The calls of signing in and out, and what a server says before there is a
//! session.

use owncord_proto::payloads::{
    LoginOutcome, LoginReply, LoginRequest, RecoverRequest, RegisterOutcome, RegisterReply,
    RegisterRequest, RestUser, ServerInfo, VerifyTotpRequest,
};
use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use secrecy::SecretString;

use super::Transport;
use super::rest::MAX_ERROR_BODY_BYTES;
use crate::error::{SignInError, TransportError};

/// The server caps its icon at this.
const MAX_ICON_BYTES: u64 = 64 * 1024;

impl Transport {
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
            .execute_with_refusal(request, Some(token), Some(MAX_ERROR_BODY_BYTES), None)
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
}

pub(super) fn utf8<'a>(what: &'static str, body: &'a [u8]) -> Result<&'a str, DecodeError> {
    std::str::from_utf8(body).map_err(|_| DecodeError::new(what, DecodeErrorKind::Syntax, ""))
}

fn login_outcome(body: &[u8]) -> Result<LoginOutcome, SignInError> {
    let reply: LoginReply = decode_json("login reply", utf8("login reply", body)?)?;
    reply
        .into_outcome()
        .ok_or_else(|| DecodeError::new("login reply", DecodeErrorKind::Shape, "").into())
}
