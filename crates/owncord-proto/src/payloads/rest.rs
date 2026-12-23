//! Sign-in REST bodies (OwnCord `docs/api.md`: "POST /api/v1/auth/login",
//! "POST /api/v1/auth/verify-totp", "POST /api/v1/auth/register",
//! "POST /api/v1/auth/recover", "GET /api/v1/server-info", "Standard Error
//! Response").

use super::expose_secret;
use crate::RestErrorCode;
use crate::ids::{MessageId, UserId};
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

/// Who may create an account on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationMode {
    /// Nobody.
    Closed,
    /// Anyone with an invite code.
    Invite,
    /// Anyone; an admin approves each account.
    Approval,
    /// Anyone.
    Open,
    /// Not said, or a mode this build does not know.
    #[default]
    #[serde(other)]
    Unknown,
}

impl RegistrationMode {
    /// Whether the form must ask for an invite code. An unknown mode counts
    /// as [`RegistrationMode::Invite`], the server's default: guessing wider
    /// would hide a field the server may need.
    #[must_use]
    pub fn needs_invite(self) -> bool {
        matches!(self, Self::Invite | Self::Unknown)
    }
}

/// `GET /api/v1/server-info` (public): what a client needs before sign-in.
/// `Debug` gives the name's length only (LOG-3).
#[derive(Clone, PartialEq, Eq, Default, Deserialize)]
pub struct ServerInfo {
    /// The operator's server name; shown only after sanitising.
    #[serde(default)]
    pub name: String,
    /// The protocol epoch the server speaks.
    #[serde(default)]
    pub protocol_epoch: Option<u32>,
    /// Who may create an account.
    #[serde(default)]
    pub registration_mode: RegistrationMode,
    /// Message retention; absent when the server does not say.
    #[serde(default)]
    pub retention: Option<ServerRetention>,
    /// The server icon's content hash as sent; empty when there is none. Use
    /// [`ServerInfo::icon_hash`].
    #[serde(default)]
    pub icon: String,
}

/// The `retention` object of [`ServerInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct ServerRetention {
    /// Days messages are kept; `0` keeps them for good.
    #[serde(default)]
    pub messages_days: u32,
}

impl std::fmt::Debug for ServerInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerInfo")
            .field("name_len", &self.name.len())
            .field("protocol_epoch", &self.protocol_epoch)
            .field("registration_mode", &self.registration_mode)
            .field("retention", &self.retention)
            .field("icon", &self.icon_hash())
            .finish()
    }
}

impl ServerInfo {
    /// The icon's hash when the server has an icon: 16 lower-case hex
    /// digits. Anything else counts as no icon.
    #[must_use]
    pub fn icon_hash(&self) -> Option<&str> {
        let ok = self.icon.len() == 16
            && self
                .icon
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        ok.then_some(self.icon.as_str())
    }
}

/// `GET /api/v1/health` (public): `{"status", "uptime", "online_users"}`;
/// a degraded server answers 503 with the same shape.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HealthReply {
    /// `ok` or `degraded`.
    #[serde(default)]
    pub status: String,
    /// Members connected now; absent from an older server.
    #[serde(default)]
    pub online_users: Option<u32>,
}

/// A REST error body: `{"error": CODE, "message": text}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RestError {
    /// The error code (`error_codes.rest`).
    pub error: String,
    /// Server text; shown only after sanitising.
    #[serde(default)]
    pub message: String,
    /// With a banned-account 403: the owner's appeal contact.
    #[serde(default)]
    pub appeal_contact: Option<String>,
}

impl RestError {
    /// The typed code; `None` for one this build does not know.
    pub fn code(&self) -> Option<RestErrorCode> {
        RestErrorCode::from_wire(&self.error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::ExposeSecret;

    #[test]
    fn a_health_reply_reads_with_or_without_a_count() {
        let r: HealthReply =
            serde_json::from_str(r#"{"status":"ok","uptime":86400,"online_users":3}"#).unwrap();
        assert_eq!(r.online_users, Some(3));
        let r: HealthReply = serde_json::from_str(r#"{"status":"ok"}"#).unwrap();
        assert_eq!(r.online_users, None);
    }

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

    #[test]
    fn server_info_reads_and_never_guesses_a_wider_mode() {
        let info: ServerInfo = serde_json::from_str(
            r#"{"name":"Friends","protocol_epoch":2,"browser_client_enabled":false,
                "registration_mode":"open","retention":{"messages_days":30},
                "upload":{"transfer_lifetime_seconds":1600},"icon":"0123456789abcdef"}"#,
        )
        .unwrap();
        assert_eq!(info.protocol_epoch, Some(2));
        assert!(!format!("{info:?}").contains("Friends"), "LOG-3");
        assert_eq!(info.registration_mode, RegistrationMode::Open);
        assert!(!info.registration_mode.needs_invite());
        assert_eq!(info.retention.map(|r| r.messages_days), Some(30));
        assert_eq!(info.icon_hash(), Some("0123456789abcdef"));

        let newer: ServerInfo =
            serde_json::from_str(r#"{"registration_mode":"by_postcard","icon":"../x"}"#).unwrap();
        assert_eq!(newer.registration_mode, RegistrationMode::Unknown);
        assert!(newer.registration_mode.needs_invite());
        assert_eq!(newer.icon_hash(), None);
        assert_eq!(newer.retention, None, "not said is not \"for good\"");
        let older: ServerInfo = serde_json::from_str("{}").unwrap();
        assert!(older.registration_mode.needs_invite());
        assert_eq!((older.protocol_epoch, older.icon_hash()), (None, None));
    }

    #[test]
    fn rest_error_code() {
        let e: RestError =
            serde_json::from_str(r#"{"error":"UNAUTHORIZED","message":"x"}"#).unwrap();
        assert_eq!(e.code(), Some(RestErrorCode::Unauthorized));
    }
}

/// `POST /api/v1/uploads` reply: the stored file, not yet in a message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadReply {
    /// The upload id a `chat_send` names.
    pub id: String,
    /// The file name as stored.
    pub filename: String,
    /// Size in bytes.
    pub size: u64,
    /// The type the server found in the file's own bytes.
    #[serde(default)]
    pub mime: Option<String>,
    /// Image width in pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// Image height in pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// The length of a voice message in milliseconds.
    #[serde(default)]
    pub duration_ms: Option<u32>,
    /// The loudness of a voice message, as [`super::Attachment`] has it.
    #[serde(default)]
    pub waveform: Option<String>,
}

impl From<UploadReply> for super::Attachment {
    fn from(r: UploadReply) -> Self {
        Self {
            id: r.id,
            filename: r.filename,
            size: r.size,
            mime_type: r.mime,
            url: None,
            width: r.width,
            height: r.height,
            duration_ms: r.duration_ms,
            waveform: r.waveform,
        }
    }
}

/// `GET /api/v1/channels/{id}/messages` reply (api.md). With `after` the
/// messages are oldest first; with `before`, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessagePage {
    /// The page. A message this build cannot read is left out.
    pub messages: super::Entries<super::ChatMessage>,
    /// More messages exist in the requested direction.
    #[serde(default)]
    pub has_more: bool,
}

impl MessagePage {
    /// The id of every message the server listed, the unreadable ones
    /// included.
    pub fn ids(&self) -> impl Iterator<Item = MessageId> + '_ {
        let skipped = self.messages.skipped_ids().iter();
        self.messages
            .iter()
            .map(|m| m.id)
            .chain(skipped.filter_map(|id| MessageId::new(*id)))
    }
}

/// `GET /api/v1/channels/{id}/messages/around/{messageId}` reply (api.md):
/// the window of history centred on one message, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AroundPage {
    /// The window, oldest first. A message this build cannot read is left
    /// out.
    pub messages: super::Entries<super::ChatMessage>,
    /// Older history exists before the window.
    #[serde(default)]
    pub has_more_before: bool,
    /// Newer history exists after the window: a client showing it is
    /// detached from the live tail.
    #[serde(default)]
    pub has_more_after: bool,
}

#[cfg(test)]
mod around_tests {
    use super::*;

    #[test]
    fn decodes_the_documented_reply() {
        let p: AroundPage = serde_json::from_str(
            r#"{"messages":[{"id":5,"channel_id":1,"user":{"id":2,"username":"a"},
            "content":"x","timestamp":"2026-03-14T10:30:00Z"}],
            "has_more_before":true,"has_more_after":false}"#,
        )
        .unwrap();
        assert_eq!(p.messages.len(), 1);
        assert!(p.has_more_before && !p.has_more_after);
    }
}

/// `GET /api/v1/channels/{id}/messages/{messageId}/reactions/{emoji}/users`
/// reply: who reacted with one emoji, oldest first, at most 100.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionUsers {
    /// The users.
    #[serde(default)]
    pub users: Vec<ReactionUser>,
}

/// One user of [`ReactionUsers`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionUser {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: String,
}
