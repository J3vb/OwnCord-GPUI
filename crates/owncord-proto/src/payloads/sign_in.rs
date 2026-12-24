//! Sign-in REST bodies (OwnCord `docs/api.md`: "POST /api/v1/auth/login",
//! "POST /api/v1/auth/verify-totp", "POST /api/v1/auth/register",
//! "POST /api/v1/auth/recover").

use super::expose_secret;
use crate::ids::UserId;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `POST /api/v1/auth/login` request body.
#[derive(Serialize)]
pub struct LoginRequest {
    /// Account handle.
    pub username: String,
    /// Password; never logged, zeroized on drop.
    #[serde(serialize_with = "expose_secret")]
    pub password: SecretString,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("username_len", &self.username.len())
            .field("password", &"[redacted]")
            .finish()
    }
}

/// `POST /api/v1/auth/verify-totp` request body; sent with the partial token
/// as bearer.
#[derive(Serialize)]
pub struct VerifyTotpRequest {
    /// Six-digit code or a recovery code (TOTP data: KEY-3, LOG-1).
    #[serde(serialize_with = "expose_secret")]
    pub code: SecretString,
}

impl fmt::Debug for VerifyTotpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VerifyTotpRequest { code: [redacted] }")
    }
}

/// `POST /api/v1/auth/register` request body.
#[derive(Serialize)]
pub struct RegisterRequest {
    /// The handle asked for.
    pub username: String,
    /// Password; never logged, zeroized on drop.
    #[serde(serialize_with = "expose_secret")]
    pub password: SecretString,
    /// The invite code; empty when the server's mode needs none. A code lets
    /// its holder in, so it is treated as a secret.
    #[serde(serialize_with = "expose_secret")]
    pub invite_code: SecretString,
}

impl fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("username_len", &self.username.len())
            .field("password", &"[redacted]")
            .field("invite_code", &"[redacted]")
            .finish()
    }
}

/// `POST /api/v1/auth/recover` request body.
#[derive(Serialize)]
pub struct RecoverRequest {
    /// Account handle.
    pub username: String,
    /// The recovery kit secret, or a credential the server owner issued: the
    /// server tells them apart by shape, so both travel here.
    #[serde(serialize_with = "expose_secret")]
    pub kit_secret: SecretString,
    /// The password the account gets.
    #[serde(serialize_with = "expose_secret")]
    pub new_password: SecretString,
}

impl fmt::Debug for RecoverRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoverRequest")
            .field("username_len", &self.username.len())
            .field("kit_secret", &"[redacted]")
            .field("new_password", &"[redacted]")
            .finish()
    }
}

/// The user object of the login and TOTP replies (api.md "GET /auth/me").
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RestUser {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: String,
    /// Nickname; `null` when unset.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Avatar path or URL, or empty.
    #[serde(default)]
    pub avatar: Option<String>,
    /// Whether the account has TOTP.
    #[serde(default)]
    pub totp_enabled: bool,
}

/// The login and TOTP reply as sent. Use [`LoginReply::into_outcome`].
#[derive(Deserialize)]
pub struct LoginReply {
    /// Session token when signed in.
    #[serde(default)]
    pub token: Option<SecretString>,
    /// `true` when a TOTP step is required.
    #[serde(default)]
    pub requires_2fa: bool,
    /// Bearer for `verify-totp` when `requires_2fa`.
    #[serde(default)]
    pub partial_token: Option<SecretString>,
    /// The signed-in user (absent on the 2FA challenge).
    #[serde(default)]
    pub user: Option<RestUser>,
    /// After a recovery code: how many remain.
    #[serde(default)]
    pub recovery_codes_remaining: Option<u32>,
}

impl fmt::Debug for LoginReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginReply")
            .field("token", &self.token.as_ref().map(|_| "[redacted]"))
            .field("requires_2fa", &self.requires_2fa)
            .field(
                "partial_token",
                &self.partial_token.as_ref().map(|_| "[redacted]"),
            )
            .field("user", &self.user.as_ref().map(|u| u.id))
            .finish_non_exhaustive()
    }
}

/// What a sign-in step produced.
pub enum LoginOutcome {
    /// Signed in.
    SignedIn {
        /// The session token.
        token: SecretString,
        /// The user, when the server sent it.
        user: Option<RestUser>,
        /// Recovery codes left after a recovery-code sign-in.
        recovery_codes_remaining: Option<u32>,
    },
    /// TOTP required: call verify-totp with this partial token as bearer.
    NeedsTotp {
        /// The partial token.
        partial_token: SecretString,
    },
}

impl fmt::Debug for LoginOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedIn { user, .. } => f
                .debug_struct("SignedIn")
                .field("token", &"[redacted]")
                .field("user", &user.as_ref().map(|u| u.id))
                .finish_non_exhaustive(),
            Self::NeedsTotp { .. } => f
                .debug_struct("NeedsTotp")
                .field("partial_token", &"[redacted]")
                .finish(),
        }
    }
}

impl LoginReply {
    /// The outcome; `None` when the reply has neither a token nor a TOTP
    /// challenge (a malformed reply).
    pub fn into_outcome(self) -> Option<LoginOutcome> {
        match (self.requires_2fa, self.partial_token, self.token) {
            (true, Some(partial_token), _) => Some(LoginOutcome::NeedsTotp { partial_token }),
            (false, _, Some(token)) => Some(LoginOutcome::SignedIn {
                token,
                user: self.user,
                recovery_codes_remaining: self.recovery_codes_remaining,
            }),
            _ => None,
        }
    }
}

/// The registration reply as sent: `201` with a session, or `202` with
/// `status` when an admin has to approve the account first. Use
/// [`RegisterReply::into_outcome`].
#[derive(Deserialize)]
pub struct RegisterReply {
    /// Session token when signed in.
    #[serde(default)]
    pub token: Option<SecretString>,
    /// The new user, with a token.
    #[serde(default)]
    pub user: Option<RestUser>,
    /// `pending_approval` when the account waits for an admin.
    #[serde(default)]
    pub status: Option<String>,
}

impl fmt::Debug for RegisterReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterReply")
            .field("token", &self.token.as_ref().map(|_| "[redacted]"))
            .field("user", &self.user.as_ref().map(|u| u.id))
            .finish_non_exhaustive()
    }
}

/// What a registration produced.
pub enum RegisterOutcome {
    /// The account exists and is signed in.
    SignedIn {
        /// The session token.
        token: SecretString,
        /// The user, when the server sent it.
        user: Option<RestUser>,
    },
    /// The account exists but cannot sign in until an admin approves it.
    PendingApproval,
}

impl fmt::Debug for RegisterOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedIn { user, .. } => f
                .debug_struct("SignedIn")
                .field("token", &"[redacted]")
                .field("user", &user.as_ref().map(|u| u.id))
                .finish(),
            Self::PendingApproval => f.write_str("PendingApproval"),
        }
    }
}

impl RegisterReply {
    /// The outcome; `None` when the reply has neither a token nor the
    /// pending status (a malformed reply).
    pub fn into_outcome(self) -> Option<RegisterOutcome> {
        match (self.token, self.status.as_deref()) {
            (Some(token), _) => Some(RegisterOutcome::SignedIn {
                token,
                user: self.user,
            }),
            (None, Some("pending_approval")) => Some(RegisterOutcome::PendingApproval),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::ExposeSecret;

    #[test]
    fn login_with_totp_then_token() {
        let r: LoginReply =
            serde_json::from_str(r#"{"partial_token":"p","requires_2fa":true}"#).unwrap();
        match r.into_outcome() {
            Some(LoginOutcome::NeedsTotp { partial_token }) => {
                assert_eq!(partial_token.expose_secret(), "p");
            }
            other => panic!("{other:?}"),
        }
        let r: LoginReply = serde_json::from_str(
            r#"{"token":"t","requires_2fa":false,"user":{"id":1,"username":"alex","totp_enabled":true}}"#,
        )
        .unwrap();
        assert!(matches!(
            r.into_outcome(),
            Some(LoginOutcome::SignedIn { user: Some(_), .. })
        ));
        let empty: LoginReply = serde_json::from_str("{}").unwrap();
        assert!(empty.into_outcome().is_none());
    }

    #[test]
    fn secrets_are_redacted_in_debug() {
        let req = LoginRequest {
            username: "alex".into(),
            password: SecretString::from("pw-sentinel"),
        };
        let totp = VerifyTotpRequest {
            code: SecretString::from("123456"),
        };
        let reply: LoginReply = serde_json::from_str(
            r#"{"token":"tok-sentinel","partial_token":"part-sentinel","requires_2fa":false}"#,
        )
        .unwrap();
        let shown = format!("{req:?} {totp:?} {reply:?}");
        for secret in ["pw-sentinel", "123456", "tok-sentinel", "part-sentinel"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        let outcome = reply.into_outcome().unwrap();
        assert!(!format!("{outcome:?}").contains("tok-sentinel"));
        // The wire form does carry them.
        assert_eq!(
            serde_json::to_string(&req).unwrap(),
            r#"{"username":"alex","password":"pw-sentinel"}"#
        );
        assert_eq!(
            serde_json::to_string(&totp).unwrap(),
            r#"{"code":"123456"}"#
        );
    }

    #[test]
    fn a_registration_signs_in_or_waits_for_an_admin() {
        let read = |json| {
            serde_json::from_str::<RegisterReply>(json)
                .unwrap()
                .into_outcome()
        };
        assert!(matches!(
            read(r#"{"token":"t","requires_2fa":false,"user":{"id":2,"username":"alex"}}"#),
            Some(RegisterOutcome::SignedIn { user: Some(_), .. })
        ));
        assert!(matches!(
            read(r#"{"status":"pending_approval"}"#),
            Some(RegisterOutcome::PendingApproval)
        ));
        assert!(read(r#"{"status":"something_new"}"#).is_none());
        assert!(read("{}").is_none());
    }

    #[test]
    fn registration_and_recovery_secrets_are_redacted_in_debug() {
        let register = RegisterRequest {
            username: "alex".into(),
            password: "pw-sentinel".into(),
            invite_code: "invite-sentinel".into(),
        };
        let recover = RecoverRequest {
            username: "alex".into(),
            kit_secret: "kit-sentinel".into(),
            new_password: "new-sentinel".into(),
        };
        let reply: RegisterReply = serde_json::from_str(r#"{"token":"tok-sentinel"}"#).unwrap();
        let shown = format!("{register:?} {recover:?} {reply:?}");
        assert!(!shown.contains("sentinel"), "{shown}");
        let outcome = reply.into_outcome().unwrap();
        assert!(!format!("{outcome:?}").contains("sentinel"));
        assert_eq!(
            serde_json::to_string(&register).unwrap(),
            r#"{"username":"alex","password":"pw-sentinel","invite_code":"invite-sentinel"}"#
        );
        assert_eq!(
            serde_json::to_string(&recover).unwrap(),
            r#"{"username":"alex","kit_secret":"kit-sentinel","new_password":"new-sentinel"}"#
        );
    }
}
