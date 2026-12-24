//! The running session of each server voice channel: since when somebody has
//! been in it, and the status line the people in it set (protocol.md
//! "voice_channel_session").
//!
//! `ready` replaces the whole set, a frame replaces one entry when its `rev`
//! is newer, and a channel nobody is in any more loses its entry. The last
//! `rev` of a dropped session is remembered, so a frame of it that lands
//! afterwards stays out. Ported from J3vb/OwnCord
//! `Client/src/stores/voiceSessions.store.ts`.

use std::collections::BTreeMap;
use std::sync::Arc;

use owncord_proto::payloads::{MAX_VOICE_STATUS_CHARS, VoiceChannelSession};
use owncord_proto::{ChannelId, UserId};

use crate::rows::clean_name;

/// Ended sessions remembered; past it the one with the lowest channel id
/// goes.
const MAX_ENDED: usize = 512;

/// One voice channel in use.
#[derive(Clone, PartialEq, Eq)]
pub struct VoiceRoom {
    /// The channel.
    pub channel: ChannelId,
    /// When the session started, on this device's clock (Unix ms); `None`
    /// when the server did not say.
    pub started_at_ms: Option<i64>,
    /// The status line; empty for none.
    pub status: Arc<str>,
    /// Who set it.
    pub status_by: Option<UserId>,
}

impl std::fmt::Debug for VoiceRoom {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceRoom")
            .field("channel", &self.channel)
            .field("started_at_ms", &self.started_at_ms)
            .field("status_len", &self.status.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Held {
    room: VoiceRoom,
    rev: u64,
}

/// The sessions one connection knows.
#[derive(Debug, Default)]
pub struct VoiceRooms {
    rooms: BTreeMap<ChannelId, Held>,
    ended: BTreeMap<ChannelId, u64>,
}

/// `offset` is the server's clock minus this device's, in ms.
fn held(s: &VoiceChannelSession, offset: i64) -> Held {
    let status: String = s.status.chars().take(MAX_VOICE_STATUS_CHARS).collect();
    let status = clean_name(&status);
    Held {
        rev: s.rev,
        room: VoiceRoom {
            channel: s.channel_id,
            started_at_ms: (s.started_at_ms > 0).then(|| s.started_at_ms.saturating_sub(offset)),
            status_by: s.status_by.filter(|_| !status.is_empty()),
            status,
        },
    }
}

impl VoiceRooms {
    /// Every session, by channel id.
    pub fn list(&self) -> Arc<[VoiceRoom]> {
        self.rooms.values().map(|h| h.room.clone()).collect()
    }

    /// `ready.voice_channel_sessions`. Returns whether anything changed.
    pub fn replace(&mut self, list: &[VoiceChannelSession], offset: i64) -> bool {
        let before = self.list();
        self.ended.clear();
        self.rooms = list
            .iter()
            .map(|s| (s.channel_id, held(s, offset)))
            .collect();
        before != self.list()
    }

    /// A `voice_channel_session` frame. Returns whether anything changed.
    pub fn apply(&mut self, s: &VoiceChannelSession, offset: i64) -> bool {
        let known = self.rooms.get(&s.channel_id).map(|h| h.rev);
        if known
            .or_else(|| self.ended.get(&s.channel_id).copied())
            .is_some_and(|rev| rev >= s.rev)
        {
            return false;
        }
        self.ended.remove(&s.channel_id);
        let next = held(s, offset);
        let changed = self
            .rooms
            .get(&s.channel_id)
            .is_none_or(|h| h.room != next.room);
        self.rooms.insert(s.channel_id, next);
        changed
    }

    /// Drops the sessions of channels nobody is in. Returns whether any
    /// was.
    pub fn prune(&mut self, occupied: impl Fn(ChannelId) -> bool) -> bool {
        let gone: Vec<(ChannelId, u64)> = self
            .rooms
            .iter()
            .filter(|(c, _)| !occupied(**c))
            .map(|(c, h)| (*c, h.rev))
            .collect();
        for (channel, rev) in &gone {
            self.rooms.remove(channel);
            self.ended.insert(*channel, *rev);
        }
        while self.ended.len() > MAX_ENDED {
            self.ended.pop_first();
        }
        !gone.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(channel: i64, rev: u64, status: &str) -> VoiceChannelSession {
        serde_json::from_value(serde_json::json!({
            "channel_id": channel, "started_at_ms": 10_000, "status": status,
            "status_by": 2, "rev": rev
        }))
        .unwrap()
    }

    #[test]
    fn the_highest_rev_wins_and_times_are_local() {
        let mut r = VoiceRooms::default();
        assert!(r.apply(&session(10, 4, "raid"), 500));
        assert!(!r.apply(&session(10, 3, "old"), 500), "out of order");
        assert!(!r.apply(&session(10, 5, "raid"), 500), "same content");
        let room = r.list()[0].clone();
        assert_eq!((room.started_at_ms, &*room.status), (Some(9_500), "raid"));
        assert!(r.apply(&session(10, 6, ""), 500));
        assert_eq!(r.list()[0].status_by, None);
    }

    #[test]
    fn a_late_frame_of_an_ended_session_stays_out() {
        let mut r = VoiceRooms::default();
        r.apply(&session(10, 4, "raid"), 0);
        assert!(!r.prune(|_| true));
        assert!(r.prune(|_| false));
        assert!(!r.apply(&session(10, 4, "raid"), 0));
        assert!(r.list().is_empty());
        assert!(r.apply(&session(10, 5, ""), 0), "the next session");
    }

    #[test]
    fn ready_replaces_the_set() {
        let mut r = VoiceRooms::default();
        r.apply(&session(10, 4, "raid"), 0);
        assert!(r.replace(&[session(11, 1, "")], 0));
        assert_eq!(r.list().len(), 1);
        assert!(!r.replace(&[session(11, 1, "")], 0));
    }
}
