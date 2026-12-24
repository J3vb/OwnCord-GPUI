//! Server-wide frames outside chat and members (protocol.md "Channel
//! Updates", "sidebar_pin", "channel_categories", the policy frames and
//! `server_settings`, `emoji_update` and `sticker_update`), and what
//! `GET /api/v1/server-info` and `GET /api/v1/health` answer.

use serde::{Deserialize, Deserializer, Serialize};

use super::{
    ClientPayload, GameActivityPolicy, NotificationDefault, ServerPayload, VideoBitrateCap,
    VoiceTextChat,
};
use crate::ids::{CategoryId, ChannelId};
use crate::{ClientMsgType, ServerMsgType};

/// The viewer's sidebar pins: `ready.sidebar_pins`, `sidebar_pins_update`
/// and the list part of `sidebar_pin_ok`. The higher `rev` wins.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SidebarPins {
    /// The whole list, oldest pin first.
    pub channel_ids: Vec<ChannelId>,
    /// Rises with every real change and every access resend.
    pub rev: u64,
}

/// `sidebar_pin` (client to server): pins or unpins one channel or DM in
/// the viewer's sidebar. Answered with `sidebar_pin_ok` or an `error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SidebarPin {
    /// The channel or DM.
    pub channel_id: ChannelId,
    /// Pin (`true`) or unpin.
    pub pinned: bool,
}

impl ClientPayload for SidebarPin {
    const TYPE: ClientMsgType = ClientMsgType::SidebarPin;
}

/// `sidebar_pins_update` (targeted, unsequenced).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct SidebarPinsUpdate(pub SidebarPins);

impl ServerPayload for SidebarPinsUpdate {
    const TYPE: ServerMsgType = ServerMsgType::SidebarPinsUpdate;
}

/// `sidebar_pin_ok` (direct reply to `sidebar_pin`): carries the same list
/// and rev as `sidebar_pins_update`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SidebarPinOk {
    /// The channel the request named.
    pub channel_id: ChannelId,
    /// The state the request asked for.
    pub pinned: bool,
    /// The whole list after the request.
    pub channel_ids: Vec<ChannelId>,
    /// Its rev.
    pub rev: u64,
}

impl SidebarPinOk {
    /// The list part, applied like `sidebar_pins_update`.
    pub fn pins(&self) -> SidebarPins {
        SidebarPins {
            channel_ids: self.channel_ids.clone(),
            rev: self.rev,
        }
    }
}

impl ServerPayload for SidebarPinOk {
    const TYPE: ServerMsgType = ServerMsgType::SidebarPinOk;
}

/// One category of `channel_categories` (the same shape as
/// `ready.categories`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireCategory {
    /// Category id.
    pub id: CategoryId,
    /// Name.
    pub name: String,
    /// Sort position.
    pub position: i64,
}

/// `channel_categories` (targeted to channel managers, unsequenced): the
/// whole category list, replacing the one held.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelCategories {
    /// Every category.
    pub categories: Vec<WireCategory>,
}

impl ServerPayload for ChannelCategories {
    const TYPE: ServerMsgType = ServerMsgType::ChannelCategories;
}

/// `nsfw_ack` (direct, to the caller's other sockets): the viewer's own
/// consent for an NSFW-labelled channel changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct NsfwAck {
    /// The channel.
    pub channel_id: ChannelId,
    /// `true` after consent, `false` after revoking it.
    pub acknowledged: bool,
}

impl ServerPayload for NsfwAck {
    const TYPE: ServerMsgType = ServerMsgType::NsfwAck;
}

/// `upload_policy` (broadcast, unsequenced): the two extension lists in
/// force. The size limit, thumbnails and staged lifetime keep their
/// `auth_ok` values.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadPolicyUpdate {
    /// Refused final extensions (lowercase).
    pub blocked_extensions: Vec<String>,
    /// When non-empty, the only accepted extensions.
    pub allowed_extensions: Vec<String>,
}

impl ServerPayload for UploadPolicyUpdate {
    const TYPE: ServerMsgType = ServerMsgType::UploadPolicy;
}

impl ServerPayload for GameActivityPolicy {
    const TYPE: ServerMsgType = ServerMsgType::GameActivityPolicy;
}

impl ServerPayload for VideoBitrateCap {
    const TYPE: ServerMsgType = ServerMsgType::VideoBitrateCap;
}

impl ServerPayload for NotificationDefault {
    const TYPE: ServerMsgType = ServerMsgType::NotificationDefault;
}

impl ServerPayload for VoiceTextChat {
    const TYPE: ServerMsgType = ServerMsgType::VoiceTextChat;
}

/// Decodes a setting the client may not be able to use: a value of the
/// wrong shape reads as absent ("a client ignores ... a value it cannot
/// use", protocol.md `server_settings`).
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let raw = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(raw).ok())
}

/// `server_settings` (broadcast, unsequenced): only the settings the save
/// wrote, with the values the server now uses.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServerSettingsUpdate {
    /// The settings that changed.
    pub settings: super::ServerSettings,
}

impl ServerPayload for ServerSettingsUpdate {
    const TYPE: ServerMsgType = ServerMsgType::ServerSettings;
}

/// One custom emoji (`emoji_update`, `GET /api/v1/emoji`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireEmoji {
    /// Emoji id.
    pub id: i64,
    /// Lowercase `[a-z0-9_]{2,32}`.
    pub shortcode: String,
    /// Server-relative image path (needs the session token).
    pub url: String,
}

/// `emoji_update` (broadcast, sequenced): the whole emoji set, ordered by
/// shortcode; replaces the set held.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmojiUpdate {
    /// Every custom emoji.
    pub emoji: Vec<WireEmoji>,
}

impl ServerPayload for EmojiUpdate {
    const TYPE: ServerMsgType = ServerMsgType::EmojiUpdate;
}

/// One custom sticker (`sticker_update`, `GET /api/v1/stickers`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireSticker {
    /// Sticker id.
    pub id: i64,
    /// Display name.
    pub name: String,
    /// A related emoji or `:shortcode:` the picker searches by.
    #[serde(default)]
    pub emoji: Option<String>,
    /// Server-relative image path (needs the session token).
    pub url: String,
}

/// `sticker_update` (broadcast, sequenced): the whole sticker set, ordered
/// by name ignoring case; replaces the set held.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StickerUpdate {
    /// Every custom sticker.
    pub stickers: Vec<WireSticker>,
}

impl ServerPayload for StickerUpdate {
    const TYPE: ServerMsgType = ServerMsgType::StickerUpdate;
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
    /// Whether a QR code can sign a device in; absent from an older server.
    #[serde(default)]
    pub qr_sign_in: bool,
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
            .field("qr_sign_in", &self.qr_sign_in)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_samples_decode() {
        let pins: SidebarPinsUpdate =
            serde_json::from_str(r#"{"channel_ids":[12,40],"rev":7}"#).unwrap();
        assert_eq!(pins.0.rev, 7);
        assert_eq!(pins.0.channel_ids.len(), 2);
        let ok: SidebarPinOk = serde_json::from_str(
            r#"{"channel_id":12,"pinned":true,"channel_ids":[12,40],"rev":7}"#,
        )
        .unwrap();
        assert_eq!(ok.pins(), pins.0);
        let ask = SidebarPin {
            channel_id: ChannelId::new(12).unwrap(),
            pinned: true,
        };
        assert_eq!(
            serde_json::to_string(&ask).unwrap(),
            r#"{"channel_id":12,"pinned":true}"#
        );
        let cats: ChannelCategories = serde_json::from_str(
            r#"{"categories":[{"id":2,"name":"Hangout","position":0},{"id":5,"name":"Voice","position":1}]}"#,
        )
        .unwrap();
        assert_eq!(cats.categories[1].name, "Voice");
        let stickers: StickerUpdate = serde_json::from_str(
            r#"{"stickers":[{"id":3,"name":"Wave","emoji":"👋","url":"/api/v1/stickers/3/image"},{"id":7,"name":"Party Blob","emoji":null,"url":"/api/v1/stickers/7/image"}]}"#,
        )
        .unwrap();
        assert_eq!(stickers.stickers[1].emoji, None);
        let s: ServerSettingsUpdate =
            serde_json::from_str(r#"{"settings":{"voice_text_chat_enabled":false}}"#).unwrap();
        assert_eq!(s.settings.voice_text_chat_enabled, Some(false));
        let g: GameActivityPolicy = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(!g.enabled);
    }

    #[test]
    fn a_setting_the_client_cannot_use_reads_as_absent() {
        let s: ServerSettingsUpdate = serde_json::from_str(
            r#"{"settings":{"default_notification_level":"loud","voice_max_video_kbps":"x","game_activity_enabled":true,"new_key":1}}"#,
        )
        .unwrap();
        assert_eq!(s.settings.default_notification_level, None);
        assert_eq!(s.settings.voice_max_video_kbps, None);
        assert_eq!(s.settings.game_activity_enabled, Some(true));
    }

    #[test]
    fn a_health_reply_reads_with_or_without_a_count() {
        let r: HealthReply =
            serde_json::from_str(r#"{"status":"ok","uptime":86400,"online_users":3}"#).unwrap();
        assert_eq!(r.online_users, Some(3));
        let r: HealthReply = serde_json::from_str(r#"{"status":"ok"}"#).unwrap();
        assert_eq!(r.online_users, None);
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
}
