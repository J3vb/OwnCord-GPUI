//! Connection frames: `auth`, `auth_ok`, `auth_error`, `error`, `ping`,
//! `pong`, `server_restart` (OwnCord `docs/protocol.md`: Authentication Flow,
//! Heartbeat and Connection Liveness, Server Restart, Error Handling).

use super::{ClientPayload, ServerPayload, expose_secret, is_false};
use crate::ids::{ChannelId, RoleId, UserId};
use crate::{ClientMsgType, ServerMsgType, ServerRestartReason, WsErrorCode};
use secrecy::SecretString;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// Longest `identity_public_key` the server accepts (protocol.md, Step 1).
pub const MAX_IDENTITY_KEY_LEN: usize = 128;

/// `auth` (client to server), the first frame on every socket
/// (protocol.md "Step 1: Client Sends auth"; section 4.5 step 2).
#[derive(Serialize)]
pub struct Auth {
    /// Session token from login. Never logged (redacted `Debug`).
    #[serde(serialize_with = "expose_secret")]
    pub token: SecretString,
    /// The **applied** watermark of the current seq epoch (D-30).
    pub last_seq: u64,
    /// [`crate::PROTOCOL_EPOCH`].
    pub epoch: u32,
    /// The main pane's channel, honoured on a resume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_channel_id: Option<ChannelId>,
    /// Ask a resume for the full `ready` (a sequenced frame could not be read).
    #[serde(skip_serializing_if = "is_false")]
    pub full_state: bool,
    /// The dial follows a suspected suspend (informational).
    #[serde(skip_serializing_if = "is_false")]
    pub wake: bool,
    /// This device's voice identity public key (base64, at most 128 chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_public_key: Option<String>,
    /// Declared client features (`voice_roster`), omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<&'static str>,
}

impl ClientPayload for Auth {
    const TYPE: ClientMsgType = ClientMsgType::Auth;
}

impl Auth {
    /// The `voice_roster` client feature (protocol.md "Client features").
    pub const FEATURE_VOICE_ROSTER: &'static str = "voice_roster";

    /// Whether an identity key fits the server's rules (standard base64, at
    /// most [`MAX_IDENTITY_KEY_LEN`] characters). The server ignores a bad
    /// one, so the caller leaves it out instead of sending it.
    pub fn identity_key_is_valid(key: &str) -> bool {
        !key.is_empty()
            && key.len() <= MAX_IDENTITY_KEY_LEN
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    }
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Auth")
            .field("token", &"[redacted]")
            .field("last_seq", &self.last_seq)
            .field("epoch", &self.epoch)
            .field("active_channel_id", &self.active_channel_id)
            .field("full_state", &self.full_state)
            .field("wake", &self.wake)
            .field("identity_public_key", &self.identity_public_key.is_some())
            .field("features", &self.features)
            .finish()
    }
}

/// Which replay tier served a (re)connection (`auth_ok.replay_source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaySource {
    /// Fresh connection or full re-sync: a `ready` follows and a new seq
    /// epoch starts (section 4.5 step 4).
    None,
    /// Missed events replay from the in-memory ring.
    Buffer,
    /// Missed events replay from the persistent events table.
    Db,
    /// A source a newer server names. A `ready` may or may not follow.
    Unknown,
}

impl<'de> Deserialize<'de> for ReplaySource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        match raw.as_ref() {
            "none" => Ok(Self::None),
            "buffer" => Ok(Self::Buffer),
            "db" => Ok(Self::Db),
            _ => Ok(Self::Unknown),
        }
    }
}

/// The signed-in user in `auth_ok` (protocol.md "Step 2"). Only the fields
/// this client reads; the rest are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SelfUser {
    /// User id.
    pub id: UserId,
    /// Unique handle.
    pub username: String,
    /// Nickname to render instead of `username`; `null` when unset.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Avatar path or URL; `null` or empty when unset. Never fetched as is
    /// (TLS-8): the image layer validates it first.
    #[serde(default)]
    pub avatar: Option<String>,
    /// Lowercase name of the top role.
    #[serde(default)]
    pub role: Option<String>,
    /// Every role held, top role first.
    #[serde(default)]
    pub role_ids: Vec<RoleId>,
    /// The user's own true status (`invisible` included).
    #[serde(default)]
    pub status: Option<String>,
    /// The custom status line; `null` when unset.
    #[serde(default)]
    pub custom_status: Option<String>,
    /// When the server clears it (RFC 3339); `null` for never.
    #[serde(default)]
    pub custom_status_expires_at: Option<String>,
}

/// `auth_ok.upload_policy` and the `upload_policy` frame.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadPolicy {
    /// Largest accepted upload in bytes; `0` means uploads are disabled.
    pub max_upload_bytes: u64,
    /// Refused final extensions (lowercase), empty when none.
    #[serde(default)]
    pub blocked_extensions: Vec<String>,
    /// When non-empty, the only accepted extensions.
    #[serde(default)]
    pub allowed_extensions: Vec<String>,
    /// The server serves `/files/{id}/thumb`.
    #[serde(default)]
    pub thumbnails: bool,
    /// How long an unlinked upload is kept; older servers omit it.
    #[serde(default)]
    pub staged_lifetime_seconds: Option<u64>,
}

/// `auth_ok.game_activity_policy` and the `game_activity_policy` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct GameActivityPolicy {
    /// Game activity is shown on this server right now. Outranks
    /// `ready.capabilities.game_activity` (section 4.5 step 6).
    pub enabled: bool,
}

/// `auth_ok.video_bitrate_cap` and the `video_bitrate_cap` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VideoBitrateCap {
    /// Upload cap per person in bits per second; `0` = no cap.
    pub max_video_bitrate: u64,
}

/// An admin's default notification level, for the server or one channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotificationLevel {
    /// `""`: no default set.
    #[default]
    Unset,
    /// `"all"`.
    All,
    /// `"mentions"`.
    Mentions,
}

impl<'de> Deserialize<'de> for NotificationLevel {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        match raw.as_ref() {
            "" => Ok(Self::Unset),
            "all" => Ok(Self::All),
            "mentions" => Ok(Self::Mentions),
            _ => Err(serde::de::Error::custom("unknown notification level")),
        }
    }
}

/// `auth_ok.notification_default` and the `notification_default` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct NotificationDefault {
    /// The admin's default level; one this build does not know reads as
    /// unset.
    #[serde(deserialize_with = "known_level")]
    pub level: NotificationLevel,
}

fn known_level<'de, D: Deserializer<'de>>(d: D) -> Result<NotificationLevel, D::Error> {
    let raw = String::deserialize(d)?;
    let known = NotificationLevel::deserialize(serde::de::value::StrDeserializer::<
        serde::de::value::Error,
    >::new(&raw));
    Ok(known.unwrap_or(NotificationLevel::Unset))
}

/// `auth_ok.voice_text_chat` and the `voice_text_chat` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VoiceTextChat {
    /// Voice channel text chat is switched on server-wide.
    pub enabled: bool,
}

/// `auth_ok.server_settings` and the `server_settings` frame: settings keyed
/// by name; a client applies the keys it knows. Every field is optional
/// (older servers omit keys), and a value of a shape this build cannot use
/// reads as absent.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct ServerSettings {
    /// `""`, `"all"` or `"mentions"`.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub default_notification_level: Option<NotificationLevel>,
    /// Voice channel text chat switch.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub voice_text_chat_enabled: Option<bool>,
    /// Game activity switch.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub game_activity_enabled: Option<bool>,
    /// Video cap in kbit/s, `0` = none.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub voice_max_video_kbps: Option<u64>,
    /// Absent means off (a server older than the switch).
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub voice_video_fec_enabled: Option<bool>,
}

/// `auth_ok` (server to client, direct). The policy fields are applied on
/// every `auth_ok`, connect and resume alike (section 4.5 step 4). Each is
/// optional because older servers omit it; the protocol names the fallback.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AuthOk {
    /// The signed-in user.
    pub user: SelfUser,
    /// Server display name.
    pub server_name: String,
    /// Message of the day.
    #[serde(default)]
    pub motd: Option<String>,
    /// Which replay tier served this connection.
    pub replay_source: ReplaySource,
    /// Upload policy; absent means the 100 MiB default.
    #[serde(default)]
    pub upload_policy: Option<UploadPolicy>,
    /// Game activity switch; absent leaves the answer to `ready`.
    #[serde(default)]
    pub game_activity_policy: Option<GameActivityPolicy>,
    /// Video bitrate cap; absent means no cap.
    #[serde(default)]
    pub video_bitrate_cap: Option<VideoBitrateCap>,
    /// Server notification default; absent means none.
    #[serde(default)]
    pub notification_default: Option<NotificationDefault>,
    /// Voice text chat switch; absent means on.
    #[serde(default)]
    pub voice_text_chat: Option<VoiceTextChat>,
    /// Every server setting a client follows.
    #[serde(default)]
    pub server_settings: Option<ServerSettings>,
}

impl ServerPayload for AuthOk {
    const TYPE: ServerMsgType = ServerMsgType::AuthOk;
}

/// `auth_error` (server to client); the server closes with 1008 after it
/// (protocol.md "Step 3"). Terminal for the session (section 4.5).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AuthError {
    /// One of a fixed set of server messages.
    pub message: String,
    /// `protocol_epoch_unsupported` when the epoch was refused.
    #[serde(default)]
    pub code: Option<String>,
    /// The epoch the client sent.
    #[serde(default)]
    pub client_epoch: Option<u32>,
    /// The server's epoch.
    #[serde(default)]
    pub server_epoch: Option<u32>,
    /// The oldest epoch the server accepts.
    #[serde(default)]
    pub min_epoch: Option<u32>,
}

impl ServerPayload for AuthError {
    const TYPE: ServerMsgType = ServerMsgType::AuthError;
}

impl AuthError {
    /// The typed code, when there is one this build knows.
    pub fn code(&self) -> Option<WsErrorCode> {
        self.code.as_deref().and_then(WsErrorCode::from_wire)
    }
}

/// `error` (server to client): a refused command, matched to its request by
/// the envelope `id`; `SERVER_BUSY` arrives as one before `auth_ok`
/// (protocol.md "Error Handling", "Fresh-connect admission").
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ErrorFrame {
    /// The error code (`error_codes.ws`).
    pub code: String,
    /// Server text; shown only after sanitising (section 6.2).
    pub message: String,
    /// With `SERVER_BUSY`: how long to wait before redialling.
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
    /// With `THREAD_EXISTS`: the existing thread.
    #[serde(default)]
    pub thread_id: Option<ChannelId>,
}

impl ServerPayload for ErrorFrame {
    const TYPE: ServerMsgType = ServerMsgType::Error;
}

impl ErrorFrame {
    /// The typed code; `None` for a code this build does not know (shown as a
    /// generic error with the code, section 5.6).
    pub fn code(&self) -> Option<WsErrorCode> {
        WsErrorCode::from_wire(&self.code)
    }
}

/// `ping` (client to server): JSON heartbeat every 30 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Ping {}

impl ClientPayload for Ping {
    const TYPE: ClientMsgType = ClientMsgType::Ping;
}

/// `pong` (server to client): carries no payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct Pong {}

impl ServerPayload for Pong {
    const TYPE: ServerMsgType = ServerMsgType::Pong;
}

/// `server_restart` (server to client, sequenced broadcast).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ServerRestart {
    /// Why the server restarts; `None` for a reason a newer server names.
    #[serde(deserialize_with = "restart_reason")]
    pub reason: Option<ServerRestartReason>,
    /// Seconds until the drop; `0` cancels an earlier announcement.
    pub delay_seconds: u32,
    /// Upper bound of the random redial offset; older servers omit it (0).
    #[serde(default)]
    pub reconnect_spread_ms: u32,
}

impl ServerPayload for ServerRestart {
    const TYPE: ServerMsgType = ServerMsgType::ServerRestart;
}

fn restart_reason<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ServerRestartReason>, D::Error> {
    let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
    Ok(ServerRestartReason::from_wire(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PROTOCOL_EPOCH;

    fn auth(token: &str) -> Auth {
        Auth {
            token: SecretString::from(token),
            last_seq: 0,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: None,
            full_state: false,
            wake: false,
            identity_public_key: None,
            features: Vec::new(),
        }
    }

    #[test]
    fn auth_skips_unset_fields() {
        assert_eq!(
            serde_json::to_string(&auth("t")).unwrap(),
            r#"{"token":"t","last_seq":0,"epoch":2}"#
        );
    }

    #[test]
    fn auth_carries_every_resume_field() {
        let mut a = auth("t");
        a.last_seq = 41;
        a.active_channel_id = ChannelId::new(5);
        a.full_state = true;
        a.wake = true;
        a.identity_public_key = Some("QUJD".into());
        a.features = vec![Auth::FEATURE_VOICE_ROSTER];
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            r#"{"token":"t","last_seq":41,"epoch":2,"active_channel_id":5,"full_state":true,"wake":true,"identity_public_key":"QUJD","features":["voice_roster"]}"#
        );
    }

    #[test]
    fn auth_debug_redacts_the_token() {
        let shown = format!("{:?}", auth("canary-token-1234"));
        assert!(!shown.contains("canary-token-1234"), "{shown}");
        assert!(shown.contains("[redacted]"));
    }

    #[test]
    fn identity_key_rules() {
        assert!(Auth::identity_key_is_valid("QUJD+/=="));
        assert!(!Auth::identity_key_is_valid(""));
        assert!(!Auth::identity_key_is_valid("a-b"));
        assert!(!Auth::identity_key_is_valid(&"A".repeat(129)));
    }

    #[test]
    fn a_newer_servers_values_never_fail_the_frame() {
        assert_eq!(
            serde_json::from_str::<ReplaySource>(r#""archive""#).unwrap(),
            ReplaySource::Unknown
        );
        let level = |v: &str| {
            serde_json::from_str::<NotificationDefault>(&format!(r#"{{"level":"{v}"}}"#))
                .unwrap()
                .level
        };
        assert_eq!(level("friends"), NotificationLevel::Unset);
        assert_eq!(level("mentions"), NotificationLevel::Mentions);
        let settings: ServerSettings =
            serde_json::from_str(r#"{"default_notification_level":"friends"}"#).unwrap();
        assert_eq!(settings.default_notification_level, None);
        let restart: ServerRestart =
            serde_json::from_str(r#"{"reason":"moving","delay_seconds":30}"#).unwrap();
        assert_eq!((restart.reason, restart.delay_seconds), (None, 30));
        assert_eq!(
            serde_json::from_str::<ReplaySource>(r#""db""#).unwrap(),
            ReplaySource::Db
        );
        assert_eq!(
            serde_json::from_str::<NotificationLevel>(r#""""#).unwrap(),
            NotificationLevel::Unset
        );
    }

    #[test]
    fn error_frame_typed_code() {
        let e: ErrorFrame =
            serde_json::from_str(r#"{"code":"SERVER_BUSY","message":"m","retry_after_ms":3712}"#)
                .unwrap();
        assert_eq!(e.code(), Some(WsErrorCode::ServerBusy));
        assert_eq!(e.retry_after_ms, Some(3712));
        let unknown: ErrorFrame =
            serde_json::from_str(r#"{"code":"NEW_THING","message":"m"}"#).unwrap();
        assert_eq!(unknown.code(), None);
    }
}
