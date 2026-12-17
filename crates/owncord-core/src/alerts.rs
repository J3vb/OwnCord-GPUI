//! Live frames the notification policy may alert for (design note
//! `docs/architecture-notes/platform.md` section 5, D-44): live
//! `chat_message`s, `channel_activity` entries new to the session and
//! `mention_count` changes. Never `ready`, history or a resume's replayed
//! frames.

use std::sync::Arc;

use owncord_proto::payloads::{ActivityEntry, ChatMessage};
use owncord_proto::{ChannelId, SessionId};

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
}

/// Receives alert inputs from the session's reducer. Must not block: an
/// implementation queues with `try_send` and drops when full.
pub trait AlertSink: Send + Sync + 'static {
    /// One input from `session`.
    fn offer(&self, session: SessionId, alert: LiveAlert);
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
    /// An `auth_ok` at `now_ms`; `replayed` when the server replays missed
    /// frames (a buffer or database resume) rather than sending `ready`.
    pub fn auth_ok(&mut self, replayed: bool, now_ms: u64) {
        self.resumed_at = replayed.then_some(now_ms);
    }

    /// Whether `m`, arriving at `now_ms`, is a replayed frame. A frame taken
    /// as live refreshes the skew.
    pub fn is_replay(&mut self, m: &ChatMessage, now_ms: u64) -> bool {
        let Some(sent) = unix_ms(&m.timestamp.0) else {
            return false;
        };
        let replay = self.resumed_at.is_some_and(|at| {
            now_ms.saturating_sub(at) < REPLAY_WINDOW_MS && sent < signed(at) - self.skew_ms
        });
        if !replay {
            self.skew_ms = signed(now_ms) - sent;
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
    use owncord_proto::payloads::{MessageAuthor, Timestamp};
    use owncord_proto::{MessageId, UserId};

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
            timestamp: Timestamp(ts.to_string()),
            edited_at: None,
            attachments: Vec::new(),
            pinned: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            mentions_everyone: false,
            mentions_here: false,
            client_message_id: None,
            kind: None,
            webhook_author: None,
            imported_author: None,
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

    #[test]
    fn an_unreadable_timestamp_counts_as_live() {
        let mut g = ReplayGate::default();
        g.auth_ok(true, T0);
        let mut m = at(T0);
        m.timestamp = Timestamp("t".into());
        assert!(!g.is_replay(&m, T0 + 1));
    }
}
