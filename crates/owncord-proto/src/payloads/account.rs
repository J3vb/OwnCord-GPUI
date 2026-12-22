//! The account's own security routes (OwnCord `docs/api.md`: "Users /
//! Profile" and "Two-factor"): password, two-factor, recovery kit, signed-in
//! devices, API tokens and account deletion.

use super::expose_secret;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `PUT /api/v1/users/me/password` request body.
#[derive(Serialize)]
pub struct ChangePasswordRequest {
    /// The current password.
    #[serde(serialize_with = "expose_secret")]
    pub old_password: SecretString,
    /// The new one.
    #[serde(serialize_with = "expose_secret")]
    pub new_password: SecretString,
    /// Revoke the account's API tokens too.
    pub revoke_api_tokens: bool,
}

impl fmt::Debug for ChangePasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangePasswordRequest")
            .field("revoke_api_tokens", &self.revoke_api_tokens)
            .finish_non_exhaustive()
    }
}

/// The body of a route that asks for the password again.
#[derive(Serialize)]
pub struct PasswordRequest {
    /// The current password.
    #[serde(serialize_with = "expose_secret")]
    pub password: SecretString,
}

impl fmt::Debug for PasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordRequest { password: [redacted] }")
    }
}

/// `POST /api/v1/users/me/totp/confirm` request body.
#[derive(Serialize)]
pub struct ConfirmTotpRequest {
    /// The current password.
    #[serde(serialize_with = "expose_secret")]
    pub password: SecretString,
    /// The six-digit code from the authenticator app.
    #[serde(serialize_with = "expose_secret")]
    pub code: SecretString,
}

impl fmt::Debug for ConfirmTotpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConfirmTotpRequest { [redacted] }")
    }
}

/// The reply to `POST /api/v1/users/me/totp/enable`: a setup that waits for
/// its first code.
#[derive(Deserialize)]
pub struct TotpSetupReply {
    /// The `otpauth://` link an authenticator app reads.
    pub qr_uri: SecretString,
    /// Codes that sign in without the app, shown once.
    #[serde(default)]
    pub backup_codes: Vec<SecretString>,
}

impl fmt::Debug for TotpSetupReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TotpSetupReply")
            .field("qr_uri", &"[redacted]")
            .field("backup_codes", &self.backup_codes.len())
            .finish()
    }
}

/// The reply to `POST /api/v1/users/me/totp/recovery-codes`.
#[derive(Deserialize)]
pub struct RecoveryCodesReply {
    /// The new codes, shown once; the old ones stopped working.
    pub backup_codes: Vec<SecretString>,
}

impl fmt::Debug for RecoveryCodesReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryCodesReply")
            .field("backup_codes", &self.backup_codes.len())
            .finish()
    }
}

/// The body of a change that succeeded only in part (200 instead of 204).
#[derive(Debug, Default, Deserialize)]
pub struct PartialChangeReply {
    /// What did not happen; empty when all did.
    #[serde(default)]
    pub warning: String,
}

/// `GET /api/v1/users/me/recovery-kit`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RecoveryKitStatus {
    /// A kit exists and was not used.
    pub enrolled: bool,
    /// When the last kit was used, if it was.
    #[serde(default)]
    pub used_at: Option<String>,
}

/// The reply to `POST /api/v1/users/me/recovery-kit`.
#[derive(Deserialize)]
pub struct RecoveryKitReply {
    /// The kit's secret, shown once.
    #[serde(default)]
    pub kit_secret: Option<SecretString>,
}

impl fmt::Debug for RecoveryKitReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKitReply { kit_secret: [redacted] }")
    }
}

/// One signed-in device of the account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SignedInDevice {
    /// The sign-in's id.
    pub id: i64,
    /// The User-Agent it signed in with; empty when unknown.
    #[serde(default)]
    pub device: String,
    /// The address the server saw; empty when unknown.
    #[serde(default)]
    pub ip: String,
    /// When it signed in.
    pub created_at: String,
    /// When it was last used.
    pub last_used: String,
    /// This is the caller's own sign-in.
    #[serde(default)]
    pub is_current: bool,
    /// Not listed by another device since it signed in.
    #[serde(default)]
    pub unseen: bool,
}

/// `GET /api/v1/users/me/sessions`.
#[derive(Debug, Deserialize)]
pub struct SignedInDevices {
    /// The devices, newest sign-in first.
    pub sessions: Vec<SignedInDevice>,
}

/// The reply to `DELETE /api/v1/users/me/sessions`.
#[derive(Debug, Deserialize)]
pub struct SignOutEverywhereReply {
    /// The caller's own sign-in ended too.
    pub current_session_revoked: bool,
}

/// One API token of the account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiToken {
    /// The token's id.
    pub id: i64,
    /// The name it was given.
    pub label: String,
    /// When it was made.
    pub created_at: String,
    /// When it was last used, if ever.
    #[serde(default)]
    pub last_used: Option<String>,
}

/// `GET /api/v1/users/me/api-tokens`.
#[derive(Debug, Deserialize)]
pub struct ApiTokens {
    /// The live tokens.
    pub tokens: Vec<ApiToken>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_redacted_in_debug_and_sent_on_the_wire() {
        let secret = |s: &str| SecretString::from(s.to_owned());
        let change = ChangePasswordRequest {
            old_password: secret("old-sentinel"),
            new_password: secret("new-sentinel"),
            revoke_api_tokens: true,
        };
        let confirm = ConfirmTotpRequest {
            password: secret("pw-sentinel"),
            code: secret("123456"),
        };
        let password = PasswordRequest {
            password: secret("pw-sentinel"),
        };
        let setup: TotpSetupReply =
            serde_json::from_str(r#"{"qr_uri":"uri-sentinel","backup_codes":["code-sentinel"]}"#)
                .unwrap();
        let codes: RecoveryCodesReply =
            serde_json::from_str(r#"{"backup_codes":["code-sentinel"]}"#).unwrap();
        let kit: RecoveryKitReply =
            serde_json::from_str(r#"{"kit_secret":"kit-sentinel"}"#).unwrap();
        let shown = format!("{change:?} {confirm:?} {password:?} {setup:?} {codes:?} {kit:?}");
        assert!(!shown.contains("sentinel"), "{shown}");
        assert!(!shown.contains("123456"), "{shown}");
        assert_eq!(
            serde_json::to_string(&change).unwrap(),
            r#"{"old_password":"old-sentinel","new_password":"new-sentinel","revoke_api_tokens":true}"#
        );
        assert_eq!(
            serde_json::to_string(&confirm).unwrap(),
            r#"{"password":"pw-sentinel","code":"123456"}"#
        );
        assert_eq!(
            serde_json::to_string(&password).unwrap(),
            r#"{"password":"pw-sentinel"}"#
        );
    }
}
