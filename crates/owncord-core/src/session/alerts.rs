//! Live frames the notification policy may alert for (design note
//! `docs/architecture/platform.md` section 5, D-44): live
//! `chat_message`s, `channel_activity` entries new to the session and
//! `mention_count` changes. Never `ready`, history or a resume's replayed
//! frames.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_proto::payloads::{ActivityEntry, ChatMessage};
use owncord_proto::{ChannelId, MessageId, SessionId, WsErrorCode};

/// One alert input, offered once.
#[derive(Debug, Clone)]
pub enum LiveAlert {
    /// A live `chat_message` the session had not shown before.
    Message(Arc<ChatMessage>),
    /// `channel_activity` entries newer than what the session knew of their
    /// channel, or for a channel it does not track (a followed thread).
    Activity(Arc<[ActivityEntry]>),
    /// A tracked channel's mention total changed.
    MentionCount {
        /// The channel.
        channel: ChannelId,
        /// The total before this frame.
        previous: u32,
        /// The new total.
        count: u32,
    },
    /// A DM call began to ring, or was missed.
    Call(crate::session::CallEvent),
    /// A voice channel is close to the largest room size (administrators
    /// only).
    VoiceRoomWarning(owncord_proto::payloads::VoiceRoomWarning),
    /// The server refused the status the user chose.
    StatusRefused,
    /// The server refused the custom status the viewer typed, for the reason
    /// in the code.
    CustomStatusRefused(Option<WsErrorCode>),
}

/// Receives alert inputs from the session's reducer. Must not block: an
/// implementation queues with `try_send` and drops when full.
pub trait AlertSink: Send + Sync + 'static {
    /// One input from `session`.
    fn offer(&self, session: SessionId, alert: LiveAlert);
}

/// Most untracked ids (followed threads) [`AlertMemory`] remembers.
pub const MAX_UNTRACKED: usize = 1024;

/// What the session remembers to offer each alert input once: the newest
/// activity entry and the mention total of ids the unread counters do not
/// track (followed threads), bounded by [`MAX_UNTRACKED`].
#[derive(Debug, Default)]
pub struct AlertMemory {
    activity: HashMap<ChannelId, MessageId>,
    mentions: HashMap<ChannelId, u32>,
}

impl AlertMemory {
    /// The entries newer than what their channel knew, judged one by one in
    /// frame order. `known` gives a tracked channel's newest message
    /// (`Some(None)`: tracked, empty) and `None` for an untracked id.
    pub fn fresh_activity(
        &mut self,
        entries: &[ActivityEntry],
        known: impl Fn(ChannelId) -> Option<Option<MessageId>>,
    ) -> Vec<ActivityEntry> {
        let mut seen: HashMap<ChannelId, Option<MessageId>> = HashMap::new();
        let mut fresh = Vec::new();
        for e in entries {
            let c = e.channel_id;
            let tracked = known(c);
            let newest = *seen
                .entry(c)
                .or_insert_with(|| tracked.unwrap_or_else(|| self.activity.get(&c).copied()));
            if newest >= Some(e.message_id) {
                continue;
            }
            seen.insert(c, Some(e.message_id));
            if tracked.is_none() {
                remember(&mut self.activity, c, e.message_id);
            }
            fresh.push(*e);
        }
        fresh
    }

    /// The total before `count` for an untracked id (0 when first seen).
    pub fn untracked_mentions(&mut self, channel: ChannelId, count: u32) -> u32 {
        let previous = self.mentions.get(&channel).copied().unwrap_or(0);
        remember(&mut self.mentions, channel, count);
        previous
    }
}

/// Inserts, dropping another entry first when the map is full.
fn remember<V>(map: &mut HashMap<ChannelId, V>, key: ChannelId, value: V) {
    if map.len() >= MAX_UNTRACKED
        && !map.contains_key(&key)
        && let Some(evict) = map.keys().next().copied()
    {
        map.remove(&evict);
    }
    map.insert(key, value);
}

/// After a resume, how long a frame may still be judged a replay.
pub const REPLAY_WINDOW_MS: u64 = 5_000;

/// Tells a resume's replayed `chat_message`s from live ones. A replayed
/// frame predates the handshake that resumed; a live one does not. The
/// comparison is in server-clock terms, through the skew sampled from the
/// last frame taken as live, and only within [`REPLAY_WINDOW_MS`] of the
/// handshake, so an unsampled skew cannot hide live frames for long.
///
/// Ported from J3vb/OwnCord `Client/src/features/messaging/chatNotify.ts`
/// (`isReplayedFrame`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ReplayGate {
    /// Wall clock (Unix ms) of the last resuming `auth_ok`.
    resumed_at: Option<u64>,
    /// Local clock minus the server's, from the last live frame.
    skew_ms: i64,
}

impl ReplayGate {
    /// The server's clock as `ready` gave it (server minus local), so a
    /// resume is judged right before any live frame has been seen.
    pub fn server_offset(&mut self, offset_ms: i64) {
        self.skew_ms = offset_ms.saturating_neg();
    }

    /// An `auth_ok` at `now_ms`; `replayed` when the server replays missed
    /// frames (a buffer or database resume) rather than sending `ready`.
    pub fn auth_ok(&mut self, replayed: bool, now_ms: u64) {
        self.resumed_at = replayed.then_some(now_ms);
    }

    /// Whether frames arriving at `now_ms` may still be replayed ones (a
    /// resume began less than [`REPLAY_WINDOW_MS`] ago). For frames that
    /// carry no time of their own.
    pub fn resuming(&self, now_ms: u64) -> bool {
        self.resume_at(now_ms).is_some()
    }

    /// When the resume that may still replay at `now_ms` began. A wall clock
    /// set back by more than the window ends it too, or it would last until
    /// the clock is there again; a small step back is no reason to.
    fn resume_at(&self, now_ms: u64) -> Option<u64> {
        self.resumed_at
            .filter(|at| now_ms.abs_diff(*at) < REPLAY_WINDOW_MS)
    }

    /// Whether `m`, arriving at `now_ms`, is a replayed frame. A frame taken
    /// as live refreshes the skew.
    pub fn is_replay(&mut self, m: &ChatMessage, now_ms: u64) -> bool {
        let Some(sent) = unix_ms(&m.timestamp.0) else {
            return false;
        };
        let replay = (self.resume_at(now_ms))
            .is_some_and(|at| sent < signed(at).saturating_sub(self.skew_ms));
        if !replay {
            self.skew_ms = signed(now_ms).saturating_sub(sent);
        }
        replay
    }
}

fn signed(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn unix_ms(timestamp: &str) -> Option<i64> {
    let at: jiff::Timestamp = timestamp.parse().ok()?;
    Some(at.as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::UserId;
    use owncord_proto::payloads::{MessageAuthor, Timestamp};

    const T0: u64 = 1_765_929_600_000; // 2025-12-17T00:00:00Z

    fn at(ms: u64) -> ChatMessage {
        let ts = jiff::Timestamp::from_millisecond(signed(ms)).unwrap();
        ChatMessage {
            id: MessageId::new(1).unwrap(),
            channel_id: ChannelId::new(1).unwrap(),
            user: MessageAuthor {
                id: UserId::new(2).unwrap(),
                username: "a".into(),
                display_name: None,
                avatar: None,
                role: None,
            },
            content: String::new(),
            reply_to: None,
            referenced_message: None,
            thread: None,
            timestamp: Timestamp(ts.to_string()),
            edited_at: None,
            attachments: Vec::new(),
            pinned: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            mentions_everyone: false,
            mentions_here: false,
            client_message_id: None,
            kind: None,
            webhook_author: None,
            imported_author: None,
            link_previews: Vec::new(),
            group_event: None,
            call: None,
            sticker: None,
            poll: None,
            forward: None,
        }
    }

    #[test]
    fn the_offset_from_ready_judges_a_replay_before_any_live_frame() {
        let mut g = ReplayGate::default();
        g.server_offset(10_000);
        g.auth_ok(true, T0);
        assert!(g.is_replay(&at(T0 + 5_000), T0 + 100));
        assert!(!g.is_replay(&at(T0 + 10_050), T0 + 100));
    }

    #[test]
    fn a_clock_offset_past_every_date_is_taken() {
        for offset in [i64::MIN, i64::MAX] {
            let mut g = ReplayGate::default();
            g.server_offset(offset);
            g.auth_ok(true, T0);
            let _ = g.is_replay(&at(T0 + 5_000), T0 + 100);
        }
    }

    #[test]
    fn a_frame_older_than_the_resume_is_a_replay_until_the_window_ends() {
        let mut g = ReplayGate::default();
        g.auth_ok(true, T0);
        assert!(g.is_replay(&at(T0 - 60_000), T0 + 100));
        assert!(
            !g.is_replay(&at(T0 + 50), T0 + 100),
            "sent after the resume"
        );
        assert!(
            !g.is_replay(&at(T0 - 60_000), T0 + REPLAY_WINDOW_MS),
            "past the window everything is live"
        );
    }

    /// Edge case: the wall clock is set back right after a resume, by an hour
    /// or by a moment.
    #[test]
    fn a_clock_set_back_does_not_keep_a_resume_open() {
        let mut g = ReplayGate::default();
        g.auth_ok(true, T0);
        assert!(g.resuming(T0 - 20));
        assert!(g.is_replay(&at(T0 - 60_000), T0 - 20));
        let back = T0 - 3_600_000;
        assert!(!g.resuming(back));
        assert!(!g.is_replay(&at(back - 60_000), back));
        assert!(!g.resuming(T0 + REPLAY_WINDOW_MS));
    }

    #[test]
    fn a_full_resync_and_a_fresh_session_replay_nothing() {
        let mut g = ReplayGate::default();
        assert!(!g.is_replay(&at(T0 - 60_000), T0));
        g.auth_ok(false, T0);
        assert!(!g.is_replay(&at(T0 - 60_000), T0 + 1));
    }

    #[test]
    fn the_server_clock_skew_is_taken_from_live_frames() {
        let mut g = ReplayGate::default();
        // The server runs 10 s behind: a live frame stamped T0 - 10 s.
        assert!(!g.is_replay(&at(T0 - 10_000), T0));
        g.auth_ok(true, T0 + 1_000);
        assert!(
            !g.is_replay(&at(T0 - 8_000), T0 + 1_100),
            "sent after the resume in server time"
        );
        assert!(g.is_replay(&at(T0 - 9_500), T0 + 1_200));
    }

    fn entry(c: i64, m: i64) -> ActivityEntry {
        ActivityEntry {
            channel_id: ChannelId::new(c).unwrap(),
            message_id: MessageId::new(m).unwrap(),
            author_id: Some(UserId::new(2).unwrap()),
            mentions_you: false,
            mentions_everyone: false,
        }
    }

    fn ids(v: &[ActivityEntry]) -> Vec<(i64, i64)> {
        v.iter()
            .map(|e| (e.channel_id.get(), e.message_id.get()))
            .collect()
    }

    #[test]
    fn activity_is_judged_entry_by_entry_and_threads_are_remembered() {
        let mut m = AlertMemory::default();
        let known = |c: ChannelId| (c.get() == 2).then_some(MessageId::new(40));
        let frame = [
            entry(2, 51),
            entry(2, 51),
            entry(2, 50),
            entry(9, 5),
            entry(9, 5),
        ];
        assert_eq!(ids(&m.fresh_activity(&frame, known)), [(2, 51), (9, 5)]);
        let frame = [entry(9, 5), entry(9, 4), entry(9, 6)];
        assert_eq!(ids(&m.fresh_activity(&frame, known)), [(9, 6)]);
    }

    #[test]
    fn untracked_mention_totals_and_memory_stay_bounded() {
        let mut m = AlertMemory::default();
        let c = ChannelId::new(9).unwrap();
        assert_eq!(m.untracked_mentions(c, 2), 0);
        assert_eq!(m.untracked_mentions(c, 3), 2);
        for i in 100..(100 + 2 * MAX_UNTRACKED) {
            let id = i64::try_from(i).unwrap();
            m.untracked_mentions(ChannelId::new(id).unwrap(), 1);
            m.fresh_activity(&[entry(id, 1)], |_| None);
        }
        assert!(m.mentions.len() <= MAX_UNTRACKED);
        assert!(m.activity.len() <= MAX_UNTRACKED);
    }

    #[test]
    fn an_unreadable_timestamp_counts_as_live() {
        let mut g = ReplayGate::default();
        g.auth_ok(true, T0);
        let mut m = at(T0);
        m.timestamp = Timestamp("t".into());
        assert!(!g.is_replay(&m, T0 + 1));
    }
}
