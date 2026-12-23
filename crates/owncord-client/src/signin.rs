//! Sign-in flows: password, then TOTP when the server asks for it;
//! registration; account recovery.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use owncord_proto::payloads::{
    LoginOutcome, LoginRequest, RecoverRequest, RegisterOutcome, RegisterRequest, RestUser,
    VerifyTotpRequest,
};
use owncord_proto::{DecodeError, DecodeErrorKind, RestErrorCode, UserId};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;

use crate::error::SignInError;

/// A boxed `Send` future.
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The REST calls of a sign-in. [`Transport`] is the production
/// implementation; tests use a fake.
pub trait SignInApi: Send + Sync + 'static {
    /// `POST /api/v1/auth/login`.
    fn login(&self, request: LoginRequest) -> BoxFuture<'_, Result<LoginOutcome, SignInError>>;
    /// `POST /api/v1/auth/verify-totp` with the partial token as bearer.
    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> BoxFuture<'_, Result<LoginOutcome, SignInError>>;
    /// `POST /api/v1/auth/register`.
    fn register(
        &self,
        request: RegisterRequest,
    ) -> BoxFuture<'_, Result<RegisterOutcome, SignInError>>;
    /// `POST /api/v1/auth/recover`.
    fn recover(&self, request: RecoverRequest) -> BoxFuture<'_, Result<LoginOutcome, SignInError>>;
    /// `GET /api/v1/auth/me` with `token` as bearer.
    fn current_user(&self, token: SecretString) -> BoxFuture<'_, Result<RestUser, SignInError>>;
}

impl SignInApi for Transport {
    fn login(&self, request: LoginRequest) -> BoxFuture<'_, Result<LoginOutcome, SignInError>> {
        Box::pin(async move { Transport::login(self, &request).await })
    }

    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> BoxFuture<'_, Result<LoginOutcome, SignInError>> {
        Box::pin(async move { Transport::verify_totp(self, &partial_token, &request).await })
    }

    fn register(
        &self,
        request: RegisterRequest,
    ) -> BoxFuture<'_, Result<RegisterOutcome, SignInError>> {
        Box::pin(async move { Transport::register(self, &request).await })
    }

    fn recover(&self, request: RecoverRequest) -> BoxFuture<'_, Result<LoginOutcome, SignInError>> {
        Box::pin(async move { Transport::recover(self, &request).await })
    }

    fn current_user(&self, token: SecretString) -> BoxFuture<'_, Result<RestUser, SignInError>> {
        Box::pin(async move { Transport::current_user(self, &token).await })
    }
}

/// The REST call of a sign-out. [`Transport`] is the production
/// implementation; tests use a fake.
pub trait SignOutApi: Send + Sync + 'static {
    /// `POST /api/v1/auth/logout` with `token` as bearer.
    fn logout(&self, token: SecretString) -> BoxFuture<'_, Result<(), TransportError>>;
}

impl SignOutApi for Transport {
    fn logout(&self, token: SecretString) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move { Transport::logout(self, &token).await })
    }
}

/// A completed sign-in.
pub struct SignedIn {
    /// The session token (secret; goes to the keychain and the `auth` frame
    /// only).
    pub token: SecretString,
    /// The user, when the server sent it.
    pub user: Option<RestUser>,
    /// How many recovery codes are left, when one was just used.
    pub recovery_codes_remaining: Option<u32>,
    /// The token came from the keychain, so it is not written there again:
    /// a sign-out that removed it meanwhile stays complete.
    pub kept: bool,
    /// The server was not asked about the kept token: the session finds out
    /// once it reaches the server.
    pub unasked: bool,
}

impl std::fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignedIn")
            .field("token", &"[redacted]")
            .field("user", &self.user.as_ref().map(|u| u.id))
            .finish()
    }
}

/// The server wants a TOTP code. Holds the partial token.
pub struct TotpChallenge {
    partial_token: SecretString,
    api: Arc<dyn SignInApi>,
}

impl std::fmt::Debug for TotpChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TotpChallenge { partial_token: [redacted] }")
    }
}

/// The result of the password step.
#[derive(Debug)]
pub enum SignInStep {
    /// Signed in.
    SignedIn(SignedIn),
    /// A TOTP or recovery code is needed.
    NeedsTotp(TotpChallenge),
}

fn step(outcome: LoginOutcome, api: Arc<dyn SignInApi>) -> SignInStep {
    match outcome {
        LoginOutcome::SignedIn {
            token,
            user,
            recovery_codes_remaining,
        } => SignInStep::SignedIn(SignedIn {
            token,
            user,
            recovery_codes_remaining,
            kept: false,
            unasked: false,
        }),
        LoginOutcome::NeedsTotp { partial_token } => {
            SignInStep::NeedsTotp(TotpChallenge { partial_token, api })
        }
    }
}

/// The password step.
///
/// # Errors
///
/// [`SignInError`] when the request fails or is refused.
pub async fn sign_in(
    api: Arc<dyn SignInApi>,
    username: String,
    password: SecretString,
) -> Result<SignInStep, SignInError> {
    let outcome = api.login(LoginRequest { username, password }).await?;
    Ok(step(outcome, api))
}

impl TotpChallenge {
    /// Sends the code. A refused code keeps the challenge usable: the
    /// caller may try again with the returned challenge.
    ///
    /// # Errors
    ///
    /// The challenge and the error when the request fails or is refused.
    pub async fn verify(self, code: SecretString) -> Result<SignInStep, (Self, SignInError)> {
        let res = self
            .api
            .verify_totp(self.partial_token.clone(), VerifyTotpRequest { code })
            .await;
        match res {
            Ok(outcome) => Ok(step(outcome, Arc::clone(&self.api))),
            Err(e) => Err((self, e)),
        }
    }
}

/// A session kept from an earlier sign-in, tried again.
#[derive(Debug)]
pub enum KeptSession {
    /// The server still accepts it.
    Live(SignedIn),
    /// The server ended it (expired, signed out elsewhere, a new password),
    /// or it is another account's.
    Ended,
    /// The account may not sign in now. Only the sign-in itself says why.
    Refused,
}

/// Asks the server whether `token`, kept from an earlier sign-in of `user`,
/// is still a session of that account.
///
/// # Errors
///
/// [`SignInError`] when the server gave no answer about the token itself: a
/// failed connection, a server in trouble.
pub async fn check_kept_session(
    api: &dyn SignInApi,
    token: SecretString,
    user: UserId,
) -> Result<KeptSession, SignInError> {
    match api.current_user(token.clone()).await {
        Ok(found) if found.id == user => Ok(KeptSession::Live(SignedIn {
            token,
            user: Some(found),
            recovery_codes_remaining: None,
            kept: true,
            unasked: false,
        })),
        Ok(_) => Ok(KeptSession::Ended),
        Err(e) => match e.error {
            TransportError::Http {
                status: 401,
                api_code: Some(RestErrorCode::Unauthorized),
            } => Ok(KeptSession::Ended),
            TransportError::Http {
                status: 403,
                api_code: Some(RestErrorCode::Forbidden),
            } => Ok(KeptSession::Refused),
            _ => Err(e),
        },
    }
}

/// What a registration sends.
#[derive(Clone)]
pub struct Registration {
    /// The handle asked for.
    pub username: String,
    /// The password.
    pub password: SecretString,
    /// The invite code, where the server asks for one.
    pub invite: Option<SecretString>,
}

impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Registration { [redacted] }")
    }
}

/// The result of a registration.
#[derive(Debug)]
pub enum RegisterStep {
    /// The account exists and is signed in.
    SignedIn(SignedIn),
    /// The account exists; an admin has to approve it before it can sign in.
    PendingApproval,
}

/// Creates an account.
///
/// # Errors
///
/// [`SignInError`] when the request fails or is refused.
pub async fn register(
    api: Arc<dyn SignInApi>,
    registration: Registration,
) -> Result<RegisterStep, SignInError> {
    let Registration {
        username,
        password,
        invite,
    } = registration;
    let request = RegisterRequest {
        username,
        password,
        invite_code: invite.unwrap_or_default(),
    };
    Ok(match api.register(request).await? {
        RegisterOutcome::SignedIn { token, user } => RegisterStep::SignedIn(SignedIn {
            token,
            user,
            recovery_codes_remaining: None,
            kept: false,
            unasked: false,
        }),
        RegisterOutcome::PendingApproval => RegisterStep::PendingApproval,
    })
}

/// Recovers an account with its recovery kit secret or a credential from
/// the server owner. The server sets `new_password`, signs out every other
/// device and answers with a session, without the second factor.
///
/// # Errors
///
/// [`SignInError`] when the request fails or is refused; an answer asking
/// for a second factor is a decode failure, as the server never sends one.
pub async fn recover(
    api: Arc<dyn SignInApi>,
    username: String,
    secret: SecretString,
    new_password: SecretString,
) -> Result<SignedIn, SignInError> {
    let request = RecoverRequest {
        username,
        kit_secret: secret,
        new_password,
    };
    match step(api.recover(request).await?, api) {
        SignInStep::SignedIn(signed) => Ok(signed),
        SignInStep::NeedsTotp(_) => {
            Err(DecodeError::new("recover reply", DecodeErrorKind::Shape, "").into())
        }
    }
}
