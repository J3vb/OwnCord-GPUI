//! Unread counters and typing per session (design UI-08 and UI-13): the
//! sidebar's unread rows and mention pills, each server tab's dot and
//! count, and the typing line. Chatty, so it is its own entity: a typing
//! change never wakes the channel tree or the message list.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use owncord_client::types::{ChannelId, Delta, DeltaKind, SessionId, UnreadRow, UserId};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionActivity {
    unread: HashMap<ChannelId, UnreadRow>,
    typing: HashMap<ChannelId, Arc<[UserId]>>,
    /// Since when slow mode holds the viewer back.
    slow: HashMap<ChannelId, Instant>,
    /// The open DMs: their counters count toward the Direct button, not
    /// the server tab.
    dms: HashSet<ChannelId>,
}

/// Unread counters and typing, by session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Activity {
    sessions: HashMap<SessionId, SessionActivity>,
    /// Sessions that ended: a counter or typing delta after the end, even
    /// later in the same group, is dropped.
    ended: HashSet<SessionId>,
    /// Bumped on every unread counter change, so a view that draws only
    /// counters can skip typing changes.
    unread_rev: u64,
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

    /// `channel`'s counters and read pointer in `session`, when known.
    pub fn unread_row(&self, session: SessionId, channel: ChannelId) -> Option<UnreadRow> {
        self.sessions
            .get(&session)
            .and_then(|s| s.unread.get(&channel))
            .copied()
    }

    /// Whether any channel of `session` has unread messages, and its
    /// mentions summed (the server tab). DMs are not counted.
    pub fn totals(&self, session: SessionId) -> (bool, u32) {
        self.sum(session, false)
    }

    /// Whether any open DM of `session` has unread messages, and their
    /// mentions summed (the Direct button).
    pub fn dm_totals(&self, session: SessionId) -> (bool, u32) {
        self.sum(session, true)
    }

    /// Unread messages in the open DMs of `session`, summed (the taskbar
    /// badge counts a DM's every message, a channel's mentions only).
    pub fn dm_unread(&self, session: SessionId) -> u32 {
        self.sessions.get(&session).map_or(0, |s| {
            s.unread
                .iter()
                .filter(|(c, _)| s.dms.contains(c))
                .fold(0u32, |sum, (_, r)| sum.saturating_add(r.unread))
        })
    }

    fn sum(&self, session: SessionId, dms: bool) -> (bool, u32) {
        let Some(s) = self.sessions.get(&session) else {
            return (false, 0);
        };
        let rows = || {
            s.unread
                .iter()
                .filter(move |(c, _)| s.dms.contains(c) == dms)
                .map(|(_, r)| r)
        };
        let any = rows().any(|r| r.unread > 0);
        let mentions = rows().fold(0u32, |sum, r| sum.saturating_add(r.mentions));
        (any, mentions)
    }

    /// Changes with every unread counter change, never with typing.
    pub fn unread_rev(&self) -> u64 {
        self.unread_rev
    }

    /// Who is typing in `channel` of `session`.
    pub fn typing(&self, session: SessionId, channel: ChannelId) -> &[UserId] {
        self.sessions
            .get(&session)
            .and_then(|s| s.typing.get(&channel))
            .map_or(&[], |u| u)
    }

    /// When slow mode last began to hold the viewer back in `channel` of
    /// `session`.
    pub fn slow_since(&self, session: SessionId, channel: ChannelId) -> Option<Instant> {
        self.sessions.get(&session)?.slow.get(&channel).copied()
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        if self.ended.contains(&session) {
            return false;
        }
        match &delta.kind {
            DeltaKind::UnreadChanged { channel, unread } => {
                let s = self.sessions.entry(session).or_default();
                let changed = s.unread.insert(*channel, *unread) != Some(*unread);
                if changed {
                    self.unread_rev += 1;
                }
                changed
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
            DeltaKind::SlowModeStarted { channel, at } => {
                let s = self.sessions.entry(session).or_default();
                s.slow.insert(*channel, *at) != Some(*at)
            }
            DeltaKind::DmsChanged { dms } => {
                let s = self.sessions.entry(session).or_default();
                let next: HashSet<ChannelId> = dms.iter().map(|d| d.id).collect();
                if next == s.dms {
                    return false;
                }
                s.dms = next;
                self.unread_rev += 1;
                true
            }
            DeltaKind::ChannelRemoved { channel } => {
                let Some(s) = self.sessions.get_mut(&session) else {
                    return false;
                };
                s.dms.remove(channel);
                s.slow.remove(channel);
                let a = s.unread.remove(channel).is_some();
                let b = s.typing.remove(channel).is_some();
                if a {
                    self.unread_rev += 1;
                }
                a || b
            }
            DeltaKind::SessionEnded => {
                self.ended.insert(session);
                let had = self.sessions.remove(&session);
                if had.as_ref().is_some_and(|s| !s.unread.is_empty()) {
                    self.unread_rev += 1;
                }
                had.is_some()
            }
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
    fn nothing_comes_back_after_the_session_ends() {
        let s1 = SessionId::new(1).unwrap();
        let ch = ChannelId::new(1).unwrap();
        let mut a = Activity::new();
        assert!(a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: ch,
                unread: row(1, 0)
            }
        )));
        let rev = a.unread_rev();
        assert!(a.apply(&delta(1, DeltaKind::SessionEnded)));
        assert_ne!(a.unread_rev(), rev);
        // Later in the same group: dropped, not a new entry.
        assert!(!a.apply(&delta(
            1,
            DeltaKind::UnreadChanged {
                channel: ch,
                unread: row(5, 5)
            }
        )));
        assert!(!a.apply(&delta(
            1,
            DeltaKind::TypingChanged {
                channel: ch,
                users: vec![UserId::new(2).unwrap()].into()
            }
        )));
        assert_eq!(a.totals(s1), (false, 0));
        assert!(a.typing(s1, ch).is_empty());
        // Typing never moves the unread revision.
        let rev = a.unread_rev();
        a.apply(&delta(
            2,
            DeltaKind::TypingChanged {
                channel: ch,
                users: vec![UserId::new(2).unwrap()].into(),
            },
        ));
        assert_eq!(a.unread_rev(), rev);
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

    #[test]
    fn dm_counters_count_toward_the_direct_button_not_the_server_tab() {
        let s1 = SessionId::new(1).unwrap();
        let channel = ChannelId::new(1).unwrap();
        let dm = ChannelId::new(40).unwrap();
        let mut a = Activity::new();
        for (c, r) in [(channel, row(0, 0)), (dm, row(2, 1))] {
            a.apply(&delta(
                1,
                DeltaKind::UnreadChanged {
                    channel: c,
                    unread: r,
                },
            ));
        }
        // Before the DM list arrives the DM still looks like a channel.
        assert_eq!(a.totals(s1), (true, 1));
        let dm_row = owncord_client::types::DmRow {
            id: dm,
            name: "".into(),
            is_group: false,
            peers: Arc::from([]),
            owner: None,
            icon: "".into(),
            last_message: None,
            preview: "".into(),
            last_at: "".into(),
        };
        let rev = a.unread_rev();
        assert!(a.apply(&delta(
            1,
            DeltaKind::DmsChanged {
                dms: vec![Arc::new(dm_row.clone())].into()
            }
        )));
        assert_ne!(a.unread_rev(), rev);
        assert_eq!(a.totals(s1), (false, 0));
        assert_eq!(a.dm_totals(s1), (true, 1));
        assert_eq!(a.dm_unread(s1), 2);
        // The same list again changes nothing.
        assert!(!a.apply(&delta(
            1,
            DeltaKind::DmsChanged {
                dms: vec![Arc::new(dm_row)].into()
            }
        )));
        // A closed DM leaves both totals.
        a.apply(&delta(1, DeltaKind::ChannelRemoved { channel: dm }));
        assert_eq!(a.dm_totals(s1), (false, 0));
        assert_eq!(a.dm_unread(s1), 0);
    }
}
