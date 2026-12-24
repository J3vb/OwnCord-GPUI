//! Warm start (sections 8 "Startup" and 11.1, O-08, D-194): the channel
//! tree, the unread counters and the last channel of an account, and
//! how its status was chosen (D-265, D-313), kept on disk so the next session
//! has them before the server answers.
//!
//! The session seeds its state from a [`WarmStart`] when it starts and
//! hands a fresh one to its [`WarmSink`] at most every
//! [`WARM_SAVE_EVERY`] after its first `ready` (every
//! [`WARM_COUNTERS_EVERY`] when only counters moved), and once more when it
//! ends.
//! The rows hold no message bodies, no topic, no permissions and no
//! notification default: `ready` replaces all of them.

use std::sync::Arc;
use std::time::Duration;

use owncord_persist::{
    MAX_SNAPSHOT_CHANNELS, MAX_SNAPSHOT_NAME_BYTES, SnapshotChannel, SnapshotFile, SnapshotTimer,
    SnapshotUnread,
};
use owncord_proto::payloads::{ChannelKind, NotificationLevel, UserStatus};
use owncord_proto::{CategoryId, ChannelId, MessageId};

use crate::api::BoxFuture;
use crate::rows::StatusTimer;
use crate::rows::UNREAD_CAP;
use crate::rows::{ChannelRow, UnreadRow, VoiceRules, clean_name};

/// The least time between two saves while connected.
pub const WARM_SAVE_EVERY: Duration = Duration::from_secs(30);

/// The least time between two saves for counters alone: they move all the
/// time on a busy server, and the next `ready` replaces them anyway.
pub const WARM_COUNTERS_EVERY: Duration = Duration::from_secs(300);

/// How long the session waits for its last save when it ends.
pub const WARM_FINAL_SAVE: Duration = Duration::from_secs(1);

/// What a session shows before its first `ready`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WarmStart {
    /// The channel tree, in sidebar order (rows as [`WarmStart::kept`]).
    pub channels: Vec<ChannelRow>,
    /// Counters of the channels that have them.
    pub unread: Vec<(ChannelId, UnreadRow)>,
    /// The channel open in the main pane last.
    pub last_channel: Option<ChannelId>,
    /// The viewer's Idle was chosen, not automatic
    /// ([`crate::session::PresenceOut::idle_chosen`]).
    pub idle_chosen: bool,
    /// The viewer's status ends by itself.
    pub status_timer: Option<StatusTimer>,
    /// The last status chosen on this computer that the server took
    /// ([`crate::session::PresenceOut::told`]).
    pub status_told: Option<i64>,
}

/// Saves a session's [`WarmStart`].
pub trait WarmSink: Send + Sync + 'static {
    /// Writes `warm`; the future ends when it is written or refused. Calls
    /// come in order and a later one wins. `false` when the write failed
    /// (the session tries again at its next save even without a change).
    fn save(&self, warm: WarmStart) -> BoxFuture<'static, bool>;
}

/// A session's warm start: what it shows first and where it saves.
#[derive(Clone)]
pub struct Warm {
    /// Read from disk at sign-in; `None` on a first sign-in or after a
    /// corrupt file.
    pub seed: Option<WarmStart>,
    /// Where the session saves.
    pub sink: Arc<dyn WarmSink>,
}

impl std::fmt::Debug for Warm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Warm")
            .field("seeded", &self.seed.is_some())
            .finish_non_exhaustive()
    }
}

fn kind_name(kind: ChannelKind) -> Option<&'static str> {
    Some(match kind {
        ChannelKind::Text => "text",
        ChannelKind::Voice => "voice",
        ChannelKind::Announcement => "announcement",
        ChannelKind::Forum => "forum",
        ChannelKind::Unknown => return None,
    })
}

fn kind_of(name: &str) -> Option<ChannelKind> {
    Some(match name {
        "text" => ChannelKind::Text,
        "voice" => ChannelKind::Voice,
        "announcement" => ChannelKind::Announcement,
        "forum" => ChannelKind::Forum,
        _ => return None,
    })
}

fn name_ok(name: &str) -> bool {
    name.len() <= MAX_SNAPSHOT_NAME_BYTES
}

impl WarmStart {
    /// Whether nothing but the counters differs from `other`.
    pub(crate) fn differs_in_counters_alone(&self, other: &Self) -> bool {
        // Named one by one, so a new field is judged here too.
        let Self {
            channels,
            unread: _,
            last_channel,
            idle_chosen,
            status_timer,
            status_told,
        } = self;
        *channels == other.channels
            && *last_channel == other.last_channel
            && *idle_chosen == other.idle_chosen
            && *status_timer == other.status_timer
            && *status_told == other.status_told
    }

    /// The part of `row` that is kept: no topic, no permissions and no
    /// notification default.
    #[must_use]
    pub fn kept(row: &ChannelRow) -> ChannelRow {
        ChannelRow {
            topic: None,
            can_send: None,
            can_attach: None,
            can_bypass_slow_mode: None,
            slow_mode: 0,
            text_chat: None,
            can_delete_others: None,
            can_pin: None,
            can_react: None,
            notification_default: NotificationLevel::Unset,
            voice: VoiceRules::default(),
            forum: None,
            ..row.clone()
        }
    }

    /// Reads a snapshot. Rows with a bad id, an unknown type or an
    /// over-long name are left out, as are counters of channels not in the
    /// tree and a last channel that is not in it.
    #[must_use]
    pub fn from_file(file: &SnapshotFile) -> Self {
        let mut channels: Vec<ChannelRow> = Vec::new();
        for c in file.channels.iter().take(MAX_SNAPSHOT_CHANNELS) {
            let (Some(id), Some(kind)) = (ChannelId::new(c.id), kind_of(&c.kind)) else {
                continue;
            };
            let category = c.category.as_deref().filter(|n| !n.is_empty());
            if !name_ok(&c.name)
                || !category.is_none_or(name_ok)
                || channels.iter().any(|r| r.id == id)
            {
                continue;
            }
            channels.push(ChannelRow {
                id,
                name: clean_name(&c.name),
                kind,
                category_id: c.category_id.and_then(CategoryId::new),
                category: category.map(clean_name),
                category_position: c.category_position,
                position: c.position,
                topic: None,
                can_send: None,
                can_attach: None,
                can_bypass_slow_mode: None,
                slow_mode: 0,
                text_chat: None,
                can_delete_others: None,
                can_pin: None,
                can_react: None,
                nsfw: c.nsfw,
                private: c.private,
                nsfw_acknowledged: c.nsfw_acknowledged,
                notification_default: NotificationLevel::Unset,
                voice: VoiceRules::default(),
                forum: None,
            });
        }
        channels.sort_by_key(|c| (c.category_position, c.category_id, c.position, c.id));
        let known = |id: ChannelId| channels.iter().any(|c| c.id == id);
        let mut unread: Vec<(ChannelId, UnreadRow)> = Vec::new();
        for u in &file.unread {
            let Some(id) = ChannelId::new(u.channel).filter(|id| known(*id)) else {
                continue;
            };
            if unread.iter().any(|(c, _)| *c == id) {
                continue;
            }
            unread.push((
                id,
                UnreadRow {
                    unread: u.unread.min(UNREAD_CAP),
                    mentions: u.mentions,
                    last_read: u.last_read.and_then(MessageId::new),
                    last_message: u.last_message.and_then(MessageId::new),
                },
            ));
        }
        let last_channel = file
            .last_channel
            .and_then(ChannelId::new)
            .filter(|id| known(*id));
        Self {
            channels,
            unread,
            last_channel,
            idle_chosen: file.idle_chosen,
            status_timer: (file.status_timer.as_ref())
                .and_then(|t| StatusTimer::new(UserStatus::from_wire(&t.status), t.until_ms)),
            status_told: file.status_told,
        }
    }

    /// The snapshot to write. A channel of a type this build does not know
    /// is left out (the server sends it again).
    #[must_use]
    pub fn to_file(&self) -> SnapshotFile {
        SnapshotFile {
            channels: self
                .channels
                .iter()
                .filter_map(|c| {
                    Some(SnapshotChannel {
                        id: c.id.get(),
                        name: c.name.to_string(),
                        kind: kind_name(c.kind)?.to_owned(),
                        category_id: c.category_id.map(CategoryId::get),
                        category: c.category.as_deref().map(str::to_owned),
                        category_position: c.category_position,
                        position: c.position,
                        nsfw: c.nsfw,
                        private: c.private,
                        nsfw_acknowledged: c.nsfw_acknowledged,
                    })
                })
                .collect(),
            unread: self
                .unread
                .iter()
                .map(|(c, u)| SnapshotUnread {
                    channel: c.get(),
                    unread: u.unread,
                    mentions: u.mentions,
                    last_read: u.last_read.map(MessageId::get),
                    last_message: u.last_message.map(MessageId::get),
                })
                .collect(),
            last_channel: self.last_channel.map(ChannelId::get),
            idle_chosen: self.idle_chosen,
            status_timer: self.status_timer.map(|t| SnapshotTimer {
                status: t.status.as_str().to_owned(),
                until_ms: t.until_ms,
            }),
            status_told: self.status_told,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, name: &str, position: i64) -> ChannelRow {
        ChannelRow {
            id: ChannelId::new(id).unwrap(),
            name: Arc::from(name),
            kind: ChannelKind::Text,
            category_id: CategoryId::new(3),
            category: Some(Arc::from("Chat")),
            category_position: 1,
            position,
            topic: None,
            can_send: None,
            can_attach: None,
            can_bypass_slow_mode: None,
            slow_mode: 0,
            text_chat: None,
            can_delete_others: None,
            can_pin: None,
            can_react: None,
            nsfw: true,
            private: false,
            nsfw_acknowledged: true,
            notification_default: NotificationLevel::Unset,
            voice: VoiceRules::default(),
            forum: None,
        }
    }

    fn unread(n: u32) -> UnreadRow {
        UnreadRow {
            unread: n,
            mentions: 1,
            last_read: MessageId::new(40),
            last_message: MessageId::new(44),
        }
    }

    #[test]
    fn a_warm_start_round_trips_through_the_file() {
        let warm = WarmStart {
            channels: vec![row(5, "general", 1), row(6, "memes", 2)],
            unread: vec![(ChannelId::new(6).unwrap(), unread(4))],
            last_channel: ChannelId::new(6),
            idle_chosen: true,
            status_timer: StatusTimer::new(UserStatus::Idle, 1_800_000_000_000),
            status_told: Some(1_799_000_000_000),
        };
        assert_eq!(WarmStart::from_file(&warm.to_file()), warm);
    }

    #[test]
    fn bad_rows_counters_of_unknown_channels_and_a_stale_last_channel_are_dropped() {
        let mut file = WarmStart {
            channels: vec![row(5, "general", 1)],
            unread: vec![(ChannelId::new(5).unwrap(), unread(500))],
            last_channel: None,
            idle_chosen: false,
            status_timer: None,
            status_told: None,
        }
        .to_file();
        let good = file.channels[0].clone();
        for bad in [
            SnapshotChannel {
                id: 0,
                ..good.clone()
            },
            SnapshotChannel {
                kind: "stage".into(),
                ..good.clone()
            },
            SnapshotChannel {
                id: 9,
                name: "x".repeat(MAX_SNAPSHOT_NAME_BYTES + 1),
                ..good.clone()
            },
            good.clone(),
        ] {
            file.channels.push(bad);
        }
        file.unread.push(SnapshotUnread {
            channel: 9,
            ..file.unread[0]
        });
        file.last_channel = Some(9);
        let warm = WarmStart::from_file(&file);
        assert_eq!(warm.channels, vec![row(5, "general", 1)]);
        assert_eq!(
            warm.unread,
            vec![(ChannelId::new(5).unwrap(), unread(UNREAD_CAP))]
        );
        assert_eq!(warm.last_channel, None);
    }

    #[test]
    fn kept_rows_drop_the_topic_and_permissions() {
        let mut full = row(5, "general", 1);
        full.topic = Some(Arc::from("t"));
        full.can_send = Some(false);
        full.can_pin = Some(true);
        assert_eq!(WarmStart::kept(&full), row(5, "general", 1));
    }
}
