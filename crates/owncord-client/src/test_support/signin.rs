//! Sign-in results for tests above `owncord-client`: a password step that
//! signs in or asks for a code, from an endpoint that accepts anything.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::{SignInApi, SignInError, SignInStep, sign_in};
use owncord_proto::payloads::{
    LoginOutcome, LoginRequest, RecoverRequest, RegisterOutcome, RegisterRequest, RestUser,
    VerifyTotpRequest,
};
use owncord_proto::{RestErrorCode, UserId};
use owncord_transport::TransportError;
use secrecy::{ExposeSecret, SecretString};

type Reply<'a, T = LoginOutcome> =
    Pin<Box<dyn Future<Output = Result<T, SignInError>> + Send + 'a>>;

/// A sign-in endpoint that accepts every password and every code; with
/// `totp` the password step asks for a code first.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeSignIn {
    totp: bool,
}

/// The token every completed fake sign-in returns.
pub const FAKE_TOKEN: &str = "device-a";

/// The account [`FAKE_TOKEN`] belongs to.
pub const FAKE_USER: UserId = UserId::new(7).unwrap();

/// A token of a suspended account. Any other token is of an ended session.
pub const SUSPENDED_TOKEN: &str = "suspended";

impl FakeSignIn {
    /// The password step's result: [`SignInStep::NeedsTotp`] (any code
    /// passes) with `totp`, otherwise [`SignInStep::SignedIn`].
    ///
    /// # Errors
    ///
    /// Never; the type is the flow's.
    pub async fn password_step(totp: bool) -> Result<SignInStep, SignInError> {
        sign_in(
            Arc::new(Self { totp }),
            "me".to_owned(),
            SecretString::from("password"),
        )
        .await
    }

    fn signed_in() -> LoginOutcome {
        LoginOutcome::SignedIn {
            token: SecretString::from(FAKE_TOKEN),
            user: None,
            recovery_codes_remaining: None,
        }
    }
}

impl SignInApi for FakeSignIn {
    fn login(&self, _request: LoginRequest) -> Reply<'_> {
        let outcome = if self.totp {
            LoginOutcome::NeedsTotp {
                partial_token: SecretString::from("partial"),
            }
        } else {
            Self::signed_in()
        };
        Box::pin(async move { Ok(outcome) })
    }

    fn verify_totp(&self, _partial: SecretString, _request: VerifyTotpRequest) -> Reply<'_> {
        Box::pin(async { Ok(Self::signed_in()) })
    }

    fn register(&self, _request: RegisterRequest) -> Reply<'_, RegisterOutcome> {
        Box::pin(async {
            Ok(RegisterOutcome::SignedIn {
                token: SecretString::from(FAKE_TOKEN),
                user: None,
            })
        })
    }

    fn current_user(&self, token: SecretString) -> Reply<'_, RestUser> {
        let totp_enabled = self.totp;
        Box::pin(async move {
            let (status, api_code) = match token.expose_secret() {
                FAKE_TOKEN => {
                    return Ok(RestUser {
                        id: FAKE_USER,
                        username: "me".to_owned(),
                        display_name: None,
                        avatar: None,
                        totp_enabled,
                    });
                }
                SUSPENDED_TOKEN => (403, Some(RestErrorCode::Forbidden)),
                _ => (401, Some(RestErrorCode::Unauthorized)),
            };
            Err(TransportError::Http { status, api_code }.into())
        })
    }

    fn recover(&self, _request: RecoverRequest) -> Reply<'_> {
        Box::pin(async { Ok(Self::signed_in()) })
    }
}
