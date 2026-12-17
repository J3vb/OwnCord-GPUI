//! Unread counters and typing per session (design UI-08 and UI-13): the
//! sidebar's unread rows and mention pills, each server tab's dot and
//! count, and the typing line. Chatty, so it is its own entity: a typing
//! change never wakes the channel tree or the message list.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, Delta, DeltaKind, SessionId, UnreadRow, UserId};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionActivity {
    unread: HashMap<ChannelId, UnreadRow>,
    typing: HashMap<ChannelId, Arc<[UserId]>>,
}

/// Unread counters and typing, by session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Activity {
    sessions: HashMap<SessionId, SessionActivity>,
}

impl Activity {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `channel`'s unread messages (capped at 100 by the server) and
    /// mentions in `session`; zero when nothing is known.
    pub fn unread(&self, session: SessionId, channel: ChannelId) -> (u32, u32) {
        self.sessions
            .get(&session)
            .and_then(|s| s.unread.get(&channel))
            .map_or((0, 0), |r| (r.unread, r.mentions))
    }

    /// Whether any channel of `session` has unread messages, and its
    /// mentions summed (the server tab).
    pub fn totals(&self, session: SessionId) -> (bool, u32) {
        let Some(s) = self.sessions.get(&session) else {
            return (false, 0);
        };
        let any = s.unread.values().any(|r| r.unread > 0);
        let mentions = s
            .unread
            .values()
            .fold(0u32, |sum, r| sum.saturating_add(r.mentions));
        (any, mentions)
    }

    /// Who is typing in `channel` of `session`.
    pub fn typing(&self, session: SessionId, channel: ChannelId) -> &[UserId] {
        self.sessions
            .get(&session)
            .and_then(|s| s.typing.get(&channel))
            .map_or(&[], |u| u)
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::UnreadChanged { channel, unread } => {
                let s = self.sessions.entry(session).or_default();
                s.unread.insert(*channel, *unread) != Some(*unread)
            }
            DeltaKind::TypingChanged { channel, users } => {
                let s = self.sessions.entry(session).or_default();
                if users.is_empty() {
                    return s.typing.remove(channel).is_some();
                }
                if s.typing.get(channel).is_some_and(|u| u == users) {
                    return false;
                }
                s.typing.insert(*channel, Arc::clone(users));
                true
            }
            DeltaKind::ChannelRemoved { channel } => {
                let Some(s) = self.sessions.get_mut(&session) else {
                    return false;
                };
                let a = s.unread.remove(channel).is_some();
                let b = s.typing.remove(channel).is_some();
                a || b
            }
            DeltaKind::SessionEnded => self.sessions.remove(&session).is_some(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::Rev;

    use super::*;

    fn delta(session: u64, kind: DeltaKind) -> Delta {
        Delta {
            session_id: SessionId::new(session).unwrap(),
            rev: Rev::default(),
            kind,
        }
    }

    fn row(unread: u32, mentions: u32) -> UnreadRow {
        let mut r = UnreadRow::default();
        r.unread = unread;
        r.mentions = mentions;
        r
    }

    #[test]
    fn counters_sum_per_session_and_end_with_it() {
        let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let ch = |n| ChannelId::new(n).unwrap();
        let mut a = Activity::new();
        assert!(a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: ch(1),
                unread: row(3, 1)
            }
        )));
        assert!(a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: ch(2),
                unread: row(0, 2)
            }
        )));
        assert!(!a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: ch(2),
                unread: row(0, 2)
            }
        )));
        assert!(a.apply(&delta(
            2,
            DeltaKind::UnreadChanged {
                channel: ch(1),
                unread: row(0, 0)
            }
        )));
        assert_eq!(a.totals(s1), (true, 3));
        assert_eq!(a.totals(s2), (false, 0));
        assert_eq!(a.unread(s1, ch(1)), (3, 1));

        let users: Arc<[UserId]> = Arc::from([UserId::new(9).unwrap()]);
        assert!(a.apply(&delta(
            1,
            DeltaKind::TypingChanged {
                channel: ch(1),
                users
            }
        )));
        assert_eq!(a.typing(s1, ch(1)).len(), 1);
        assert!(a.apply(&delta(
            1,
            DeltaKind::TypingChanged {
                channel: ch(1),
                users: Arc::from([])
            }
        )));
        assert!(a.typing(s1, ch(1)).is_empty());

        assert!(a.apply(&delta(1, DeltaKind::SessionEnded)));
        assert_eq!(a.totals(s1), (false, 0));
        assert_eq!(a.totals(s2), (false, 0));
    }
}
