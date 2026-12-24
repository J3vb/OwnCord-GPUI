//! A voice channel's rules, a channel, its category and its unread counts.

use super::*;
use owncord_proto::payloads::{ChannelKind, NotificationLevel, ReadyChannel, WireCategory};
use owncord_proto::{CategoryId, ChannelId, MessageId, UserId};
use owncord_text::{PlainTextLimits, sanitize_plain};
use std::sync::Arc;
use std::time::Duration;

/// What a voice channel is and lets the viewer do in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceRules {
    /// The viewer may mute, deafen and disconnect people here (and move
    /// those they outrank); `None` when the server did not say.
    pub can_moderate: Option<bool>,
    /// The viewer may move people out of here; `None` when the server did
    /// not say.
    pub can_move: Option<bool>,
    /// Most people in it; 0 for no limit.
    pub max_users: u32,
    /// The server's AFK channel.
    pub afk: bool,
    /// Most cameras and shared screens in it; 0 for no limit.
    pub max_video: u32,
    /// It asks for a password.
    pub locked: bool,
    /// Joining it makes a room of one's own.
    pub join_to_create: bool,
    /// It is such a room, gone once it stood empty for a while.
    pub temporary: bool,
    /// Whose room it is.
    pub owner: Option<UserId>,
}

/// A channel in the sidebar tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    /// Channel id.
    pub id: ChannelId,
    /// Display name (plain text, sanitised before display).
    pub name: Arc<str>,
    /// Channel type.
    pub kind: ChannelKind,
    /// Category, `None` when uncategorised.
    pub category_id: Option<CategoryId>,
    /// Category name as the channel carries it (servers without category
    /// ids send only this); `None` when empty.
    pub category: Option<Arc<str>>,
    /// Category sort position.
    pub category_position: i64,
    /// Sort position within the category.
    pub position: i64,
    /// Topic.
    pub topic: Option<Arc<str>>,
    /// The viewer may post; `None` when the server did not say.
    pub can_send: Option<bool>,
    /// The viewer may attach files; `None` when the server did not say.
    pub can_attach: Option<bool>,
    /// Slow mode does not hold the viewer; `None` when the server did not
    /// say.
    pub can_bypass_slow_mode: Option<bool>,
    /// The least seconds between two messages of one member (slow mode);
    /// `0` is off.
    pub slow_mode: u32,
    /// A voice channel's own text chat choice; `None` follows the server's
    /// switch ([`ServerPolicies::voice_text_chat`]).
    pub text_chat: Option<bool>,
    /// The viewer may delete other members' messages; `None` when the
    /// server did not say (DMs, older servers).
    pub can_delete_others: Option<bool>,
    /// The viewer may pin; `None` when the server did not say.
    pub can_pin: Option<bool>,
    /// The viewer may react; `None` when the server did not say.
    pub can_react: Option<bool>,
    /// NSFW label.
    pub nsfw: bool,
    /// Lock flag.
    pub private: bool,
    /// The viewer consented to this NSFW-labelled channel.
    pub nsfw_acknowledged: bool,
    /// The admin's default notification level for the channel.
    pub notification_default: NotificationLevel,
    /// A voice channel's own part; the default on any other type.
    pub voice: VoiceRules,
    /// A forum's tags and rules; `None` on any other type.
    pub forum: Option<Arc<ForumBoard>>,
}

impl ChannelRow {
    /// Builds a row from the wire object.
    pub fn from_wire(c: &ReadyChannel) -> Self {
        Self {
            id: c.id,
            name: clean_name(&c.name),
            kind: c.kind,
            category_id: c.category_id,
            category: c
                .category
                .as_deref()
                .map(clean_name)
                .filter(|n| !n.is_empty()),
            category_position: c.category_position,
            position: c.position,
            topic: c
                .topic
                .as_deref()
                .map(|t| Arc::from(&*sanitize_plain(t, TOPIC_LIMITS))),
            can_send: c.can_send,
            can_attach: c.can_attach,
            can_bypass_slow_mode: c.can_bypass_slow_mode,
            slow_mode: c.slow_mode,
            text_chat: match c.text_chat.as_deref() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            },
            can_delete_others: c.can_delete_others,
            can_pin: c.can_pin,
            can_react: c.can_react,
            nsfw: c.nsfw,
            private: c.private,
            nsfw_acknowledged: c.nsfw_acknowledged,
            notification_default: c.default_notification_level.unwrap_or_default(),
            voice: VoiceRules {
                can_moderate: c.can_moderate_voice,
                can_move: c.can_move_voice,
                max_users: c.voice_max_users,
                afk: c.afk,
                max_video: c.voice_max_video,
                locked: c.password_protected,
                join_to_create: c.join_to_create,
                temporary: c.temp_room,
                owner: c.temp_owner_id,
            },
            forum: (c.forum.as_ref()).map(|f| Arc::new(ForumBoard::from_wire(f))),
        }
    }

    /// Applies a `channel_update`: the frame is the whole channel, except
    /// per-viewer verdicts, which it never carries (an absent verdict keeps
    /// the earlier value, protocol.md "channel_update").
    #[must_use]
    pub fn updated_by(&self, c: &ReadyChannel) -> Self {
        let mut next = Self::from_wire(c);
        next.can_send = next.can_send.or(self.can_send);
        next.can_attach = next.can_attach.or(self.can_attach);
        next.can_bypass_slow_mode = next.can_bypass_slow_mode.or(self.can_bypass_slow_mode);
        next.can_delete_others = next.can_delete_others.or(self.can_delete_others);
        next.can_pin = next.can_pin.or(self.can_pin);
        next.can_react = next.can_react.or(self.can_react);
        next.voice.can_moderate = next.voice.can_moderate.or(self.voice.can_moderate);
        next.voice.can_move = next.voice.can_move.or(self.voice.can_move);
        // Per viewer: only `ready` and `nsfw_ack` carry it. The server drops
        // it with the label, so a label put back asks again.
        next.nsfw_acknowledged = self.nsfw_acknowledged && next.nsfw;
        next
    }

    /// The channel is age-restricted and the viewer has not agreed to view
    /// it: none of its content is asked for or shown.
    #[must_use]
    pub fn needs_age_consent(&self) -> bool {
        self.nsfw && !self.nsfw_acknowledged
    }

    /// How long slow mode holds the viewer back after a message, if it
    /// does. A server that does not say whether the viewer is exempt is
    /// left to judge itself.
    pub fn slow_mode(&self) -> Option<Duration> {
        (self.slow_mode > 0 && self.can_bypass_slow_mode == Some(false))
            .then(|| Duration::from_secs(self.slow_mode.into()))
    }
}

/// A channel topic: one line, as long as the server lets it be.
const TOPIC_LIMITS: PlainTextLimits = PlainTextLimits {
    max_chars: 1_024,
    ..PlainTextLimits::NAME
};

/// A channel's or DM's unread counters for this viewer (protocol.md
/// "read_state", "mention_count", `ready` `channels[]`). A DM's entry is
/// cleared by the `ChannelRemoved` its reducer emits when the DM closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct UnreadRow {
    /// Unread messages, capped at 100 by the server (show "99+").
    pub unread: u32,
    /// Unread mentions, never capped.
    pub mentions: u32,
    /// The viewer's read pointer, `None` when nothing was read.
    pub last_read: Option<MessageId>,
    /// The newest live message, `None` when empty or unknown.
    pub last_message: Option<MessageId>,
}

/// A channel category (`ready.categories`, `channel_categories`; only
/// channel managers get the list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRow {
    /// Category id.
    pub id: CategoryId,
    /// Name (plain text, sanitised before display).
    pub name: Arc<str>,
    /// Sort position.
    pub position: i64,
}

impl CategoryRow {
    /// Builds a row from the wire object.
    pub fn from_wire(c: &WireCategory) -> Self {
        Self {
            id: c.id,
            name: clean_name(&c.name),
            position: c.position,
        }
    }
}

/// The server's cap on `unread_count`; the client shows it as "99+".
pub const UNREAD_CAP: u32 = 100;
