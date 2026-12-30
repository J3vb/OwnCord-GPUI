//! `ready` (server to client), the subset this client reads so far (protocol.md "Initial
//! State (ready)"). Fields not listed here are ignored.

use super::{
    DmSummary, Entries, NotificationLevel, ReadyActivity, ReadyListening, ServerPayload,
    SidebarPins, WireMember, WireRole, WireTimeout,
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
    /// Listening activity: absent on a server that knows no songs, `false`
    /// while its switch for games and songs is off.
    #[serde(default)]
    pub listening_activity: Option<bool>,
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
    /// The caller is not held to slow mode. Absent as above.
    #[serde(default)]
    pub can_bypass_slow_mode: Option<bool>,
    /// Slow mode: the least seconds between two messages of one member; `0`
    /// is off.
    #[serde(default)]
    pub slow_mode: u32,
    /// A voice channel's own text chat choice, `"on"` or `"off"`; absent
    /// while it follows the server's switch.
    #[serde(default)]
    pub text_chat: Option<String>,
    /// The caller may mute, deafen and disconnect people in this voice
    /// channel. Absent as above.
    #[serde(default)]
    pub can_moderate_voice: Option<bool>,
    /// The caller may move people out of this voice channel. Absent as
    /// above.
    #[serde(default)]
    pub can_move_voice: Option<bool>,
    /// Most people in this voice channel; 0 for no limit.
    #[serde(default)]
    pub voice_max_users: u32,
    /// Most cameras and shared screens in this voice channel; 0 for no
    /// limit.
    #[serde(default)]
    pub voice_max_video: u32,
    /// Joining this voice channel asks for a password.
    #[serde(default)]
    pub password_protected: bool,
    /// Joining this voice channel makes a temporary room of the caller's.
    #[serde(default)]
    pub join_to_create: bool,
    /// Such a room.
    #[serde(default)]
    pub temp_room: bool,
    /// Whose room it is; `0` for any other channel.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub temp_owner_id: Option<UserId>,
    /// The server's AFK voice channel.
    #[serde(default)]
    pub afk: bool,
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
    /// A forum's tags and rules; absent on any other type and on older
    /// servers.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub forum: Option<super::ForumBlock>,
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

/// One entry of `ready.threads`: a followed open thread and where the
/// viewer stands in it (protocol.md "Initial State (ready)").
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyThread {
    /// The thread.
    pub thread: super::ThreadInfo,
    /// Newest live message; `0` when empty.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub last_message_id: Option<MessageId>,
    /// The viewer's read pointer; `0` when none.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub last_read_message_id: Option<MessageId>,
    /// Unread messages.
    #[serde(default)]
    pub unread_count: u32,
    /// Unread mentions.
    #[serde(default)]
    pub mention_count: u32,
}

/// `ready` (server to client), the step-1 subset. The server sends it once
/// per full connect, so its lists are [`Entries`]: one unreadable entry never
/// costs the rest of the state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ready {
    /// Feature flags; replaced on every `ready` (section 4.5 step 6).
    pub capabilities: Capabilities,
    /// Visible guild channels.
    pub channels: Entries<ReadyChannel>,
    /// Full category list, only for channel managers.
    #[serde(default)]
    pub categories: Option<Entries<ReadyCategory>>,
    /// Everyone in voice.
    #[serde(default)]
    pub voice_states: Entries<VoiceStateRow>,
    /// The running session of every voice channel in use the viewer sees.
    #[serde(default)]
    pub voice_channel_sessions: Entries<super::VoiceChannelSession>,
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
    pub members: Entries<WireMember>,
    /// Every role, position descending.
    #[serde(default)]
    pub roles: Entries<WireRole>,
    /// Active timeouts this viewer may see; absent on an older server
    /// (show none).
    #[serde(default)]
    pub member_timeouts: Option<Entries<WireTimeout>>,
    /// When the viewer's new-member wait ends (RFC 3339 UTC); present only
    /// while it runs. Until then every channel's `can_send` is false.
    #[serde(default, deserialize_with = "super::wire::opt_time")]
    pub new_member_wait_until: Option<String>,
    /// Games being played; absent without the `game_activity` capability.
    #[serde(default)]
    pub activities: Option<Entries<ReadyActivity>>,
    /// Songs being listened to; absent without `listening_activity`.
    #[serde(default)]
    pub listening: Option<Entries<ReadyListening>>,
    /// The reader's open DMs.
    #[serde(default)]
    pub dm_channels: Entries<DmSummary>,
    /// The viewer's sidebar pins; absent without the `sidebar_pins`
    /// capability or when the server could not read them (keep the list
    /// held).
    #[serde(default)]
    pub sidebar_pins: Option<SidebarPins>,
    /// The viewer's followed open threads (with capability
    /// `thread_follows`).
    #[serde(default)]
    pub threads: Option<Entries<ReadyThread>>,
}

impl Ready {
    /// How many list entries this build could not read and left out.
    pub fn skipped(&self) -> u32 {
        fn of<T>(list: Option<&Entries<T>>) -> u32 {
            list.map_or(0, Entries::skipped)
        }
        [
            self.channels.skipped(),
            of(self.categories.as_ref()),
            self.voice_states.skipped(),
            self.voice_channel_sessions.skipped(),
            self.members.skipped(),
            self.roles.skipped(),
            of(self.member_timeouts.as_ref()),
            of(self.activities.as_ref()),
            of(self.listening.as_ref()),
            self.dm_channels.skipped(),
            of(self.threads.as_ref()),
        ]
        .into_iter()
        .fold(0, u32::saturating_add)
    }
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
    fn followed_threads_carry_their_counters() {
        let r: Ready = serde_json::from_str(
            r#"{"capabilities":{},"channels":[],"threads":[{"thread":{"id":40,"parent_id":3,
                "name":"plans","owner_id":1,"starter_message_id":7,"archived":false,
                "locked":false,"auto_archive_minutes":1440,"message_count":2,
                "last_message_at":"2026-12-22 10:26:35","created_at":"2026-12-22 10:00:00"},
                "last_message_id":9,"last_read_message_id":0,"unread_count":2,"mention_count":1}]}"#,
        )
        .unwrap();
        assert_eq!(r.skipped(), 0);
        let t = &r.threads.unwrap()[0];
        assert_eq!(t.thread.id.get(), 40);
        assert_eq!(t.thread.created_at.0, "2026-12-22T10:00:00Z");
        assert_eq!((t.unread_count, t.mention_count), (2, 1));
        assert!(t.last_read_message_id.is_none() && t.last_message_id.is_some());
    }

    #[test]
    fn a_bad_entry_costs_only_itself() {
        let r: Ready = serde_json::from_str(
            r#"{"capabilities":{},"voice_states":null,
                "channels":[{"id":1,"name":"a","type":"text","position":0},{"id":"bad"}],
                "dm_channels":[{"channel_id":5}],
                "members":[{"id":1,"username":"u"},{"id":0,"username":"x"}]}"#,
        )
        .unwrap();
        assert_eq!((r.channels.len(), r.members.len()), (1, 1));
        assert!(r.dm_channels.is_empty() && r.voice_states.is_empty());
        assert_eq!(r.skipped(), 3);
    }

    #[test]
    fn capabilities_default_to_off() {
        let c: Capabilities = serde_json::from_str("{}").unwrap();
        assert!(!c.threads && !c.forums);
        assert_eq!(c.message_retry_floor_ms, 0);
    }
}
