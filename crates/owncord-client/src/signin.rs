//! Sign-in flows: password, then TOTP when the server asks for it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use owncord_proto::payloads::{LoginOutcome, LoginRequest, RestUser, VerifyTotpRequest};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;

use crate::error::SignInError;

/// A boxed `Send` future.
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The REST calls of a sign-in. [`Transport`] is the production
/// implementation; tests use a fake.
pub trait SignInApi: Send + Sync + 'static {
    /// `POST /api/v1/auth/login`.
    fn login(&self, request: LoginRequest) -> BoxFuture<'_, Result<LoginOutcome, TransportError>>;
    /// `POST /api/v1/auth/verify-totp` with the partial token as bearer.
    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> BoxFuture<'_, Result<LoginOutcome, TransportError>>;
}

impl SignInApi for Transport {
    fn login(&self, request: LoginRequest) -> BoxFuture<'_, Result<LoginOutcome, TransportError>> {
        Box::pin(async move { Transport::login(self, &request).await })
    }

    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> BoxFuture<'_, Result<LoginOutcome, TransportError>> {
        Box::pin(async move { Transport::verify_totp(self, &partial_token, &request).await })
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
        LoginOutcome::SignedIn { token, user, .. } => {
            SignInStep::SignedIn(SignedIn { token, user })
        }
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
            Err(e) => Err((self, e.into())),
        }
    }
}
