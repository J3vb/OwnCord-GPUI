//! Server-wide frames outside chat and members (protocol.md "Channel
//! Updates", "sidebar_pin", "channel_categories", the policy frames and
//! `server_settings`, `emoji_update` and `sticker_update`).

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
}
