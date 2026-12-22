//! `ready` (server to client), the subset this client reads so far (protocol.md "Initial
//! State (ready)"). Fields not listed here are ignored; later lanes add them.

use super::{
    DmSummary, NotificationLevel, ReadyActivity, ReadyListening, ServerPayload, SidebarPins,
    WireMember, WireRole, WireTimeout,
};
use crate::ServerMsgType;
use crate::ids::{CategoryId, ChannelId, MessageId, UserId, zero_as_none};
use serde::{Deserialize, Deserializer};

/// `ready.capabilities`. Every flag defaults to `false`: a client that does
/// not see a flag shows no control for it (protocol.md "capabilities").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct Capabilities {
    /// Thread frames and the thread list route.
    #[serde(default)]
    pub threads: bool,
    /// Forum channels and posts.
    #[serde(default)]
    pub forums: bool,
    /// `thread_follow` and `thread_follow_update`.
    #[serde(default)]
    pub thread_follows: bool,
    /// `sidebar_pin` and `sidebar_pins_update`.
    #[serde(default)]
    pub sidebar_pins: bool,
    /// Game activity (outranked by `auth_ok.game_activity_policy`).
    #[serde(default)]
    pub game_activity: bool,
    /// Listening activity.
    #[serde(default)]
    pub listening_activity: bool,
    /// The server builds link cards.
    #[serde(default)]
    pub link_previews: bool,
    /// Retry window of retry-safe `chat_send`, seconds.
    #[serde(default)]
    pub message_retry_window_seconds: Option<u64>,
    /// Restore floor for new `client_message_id` times, Unix ms (0 = none).
    #[serde(default)]
    pub message_retry_floor_ms: u64,
}

/// A guild channel's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    /// `text`.
    Text,
    /// `voice`.
    Voice,
    /// `announcement`.
    Announcement,
    /// `forum`.
    Forum,
    /// A type this build does not know (additive rule): kept, not shown.
    Unknown,
}

impl<'de> Deserialize<'de> for ChannelKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Ok(match raw.as_ref() {
            "text" => Self::Text,
            "voice" => Self::Voice,
            "announcement" => Self::Announcement,
            "forum" => Self::Forum,
            _ => Self::Unknown,
        })
    }
}

/// One entry of `ready.channels`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyChannel {
    /// Channel id.
    pub id: ChannelId,
    /// Display name (plain text, sanitised before display).
    pub name: String,
    /// Channel type.
    #[serde(rename = "type")]
    pub kind: ChannelKind,
    /// Category name; `""` when none.
    #[serde(default)]
    pub category: Option<String>,
    /// Category id; `0` when none.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub category_id: Option<CategoryId>,
    /// Sort position of the category.
    #[serde(default)]
    pub category_position: i64,
    /// Sort position within the category.
    pub position: i64,
    /// Channel topic.
    #[serde(default)]
    pub topic: Option<String>,
    /// The caller may post (forums: may create a post). Absent on older
    /// servers: keep role-only behaviour, never read as `false`.
    #[serde(default)]
    pub can_send: Option<bool>,
    /// The caller may attach files.
    #[serde(default)]
    pub can_attach: Option<bool>,
    /// The caller may delete other members' messages. Absent on DMs and
    /// older servers: never read as `false`.
    #[serde(default)]
    pub can_delete_others: Option<bool>,
    /// The caller may pin and unpin messages. Absent as above.
    #[serde(default)]
    pub can_pin: Option<bool>,
    /// The caller may add reactions (false while timed out). Absent as
    /// above.
    #[serde(default)]
    pub can_react: Option<bool>,
    /// The admin's default notification level for the channel; absent while
    /// it follows the server's, and on older servers. Not per viewer: an
    /// update without it clears it.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub default_notification_level: Option<NotificationLevel>,
    /// Unread messages, capped at 100 (text, announcement, voice).
    #[serde(default)]
    pub unread_count: Option<u32>,
    /// Unread mentions (never capped).
    #[serde(default)]
    pub mention_count: Option<u32>,
    /// Newest live message; `0` when empty.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub last_message_id: Option<MessageId>,
    /// The caller's read pointer; `0` when none.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub last_read_message_id: Option<MessageId>,
    /// NSFW label.
    #[serde(default)]
    pub nsfw: bool,
    /// Channel lock flag.
    #[serde(default)]
    pub private: bool,
    /// The viewer consented to this NSFW-labelled channel. Only `ready`
    /// carries it; `channel_update` leaves it out (it is per viewer).
    #[serde(default)]
    pub nsfw_acknowledged: bool,
}

/// One entry of `ready.categories` (only for channel managers); the same
/// shape as a `channel_categories` entry.
pub type ReadyCategory = super::WireCategory;

/// One entry of `ready.voice_states`: a user in a voice channel. Used for
/// call ownership: listing the user without a local call means the call is
/// held elsewhere on the account (section 9.2).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceStateRow {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// The user.
    pub user_id: UserId,
    /// Self-muted.
    #[serde(default)]
    pub muted: bool,
    /// Self-deafened.
    #[serde(default)]
    pub deafened: bool,
    /// Muted by a moderator.
    #[serde(default)]
    pub server_muted: bool,
    /// Deafened by a moderator.
    #[serde(default)]
    pub server_deafened: bool,
    /// Camera on.
    #[serde(default)]
    pub camera: bool,
    /// Screen share on.
    #[serde(default)]
    pub screenshare: bool,
}

/// `ready` (server to client), the step-1 subset.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ready {
    /// Feature flags; replaced on every `ready` (section 4.5 step 6).
    pub capabilities: Capabilities,
    /// Visible guild channels.
    pub channels: Vec<ReadyChannel>,
    /// Full category list, only for channel managers.
    #[serde(default)]
    pub categories: Option<Vec<ReadyCategory>>,
    /// Everyone in voice.
    #[serde(default)]
    pub voice_states: Vec<VoiceStateRow>,
    /// Server clock (Unix ms) when built; older servers omit it.
    #[serde(default)]
    pub server_time_ms: Option<i64>,
    /// Server display name.
    #[serde(default)]
    pub server_name: Option<String>,
    /// Message of the day.
    #[serde(default)]
    pub motd: Option<String>,
    /// Every registered member with this viewer's view of their status.
    #[serde(default)]
    pub members: Vec<WireMember>,
    /// Every role, position descending.
    #[serde(default)]
    pub roles: Vec<WireRole>,
    /// Active timeouts this viewer may see; absent on an older server
    /// (show none).
    #[serde(default)]
    pub member_timeouts: Option<Vec<WireTimeout>>,
    /// Games being played; absent without the `game_activity` capability.
    #[serde(default)]
    pub activities: Option<Vec<ReadyActivity>>,
    /// Songs being listened to; absent without `listening_activity`.
    #[serde(default)]
    pub listening: Option<Vec<ReadyListening>>,
    /// The reader's open DMs.
    #[serde(default)]
    pub dm_channels: Vec<DmSummary>,
    /// The viewer's sidebar pins; absent without the `sidebar_pins`
    /// capability or when the server could not read them (keep the list
    /// held).
    #[serde(default)]
    pub sidebar_pins: Option<SidebarPins>,
    /// The viewer's followed threads (with capability `thread_follows`).
    #[serde(default)]
    pub threads: Option<Vec<super::ThreadInfo>>,
}

impl ServerPayload for Ready {
    const TYPE: ServerMsgType = ServerMsgType::Ready;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_channel_type_is_kept_as_unknown() {
        let c: ReadyChannel = serde_json::from_str(
            r#"{"id":3,"name":"x","type":"stage","position":0,"category_id":0}"#,
        )
        .unwrap();
        assert_eq!(c.kind, ChannelKind::Unknown);
        assert!(c.category_id.is_none());
    }

    #[test]
    fn capabilities_default_to_off() {
        let c: Capabilities = serde_json::from_str("{}").unwrap();
        assert!(!c.threads && !c.forums);
        assert_eq!(c.message_retry_floor_ms, 0);
    }
}
