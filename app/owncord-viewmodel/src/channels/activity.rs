//! Unread counters and typing per session (design UI-08 and UI-13): the
//! sidebar's unread rows and mention pills, each server tab's dot and
//! count, and the typing line. Chatty, so it is its own entity: a typing
//! change never wakes the channel tree or the message list.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use owncord_client::types::{ChannelId, Delta, DeltaKind, SessionId, UnreadRow, UserId};

use crate::revision::Revision;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionActivity {
    unread: HashMap<ChannelId, UnreadRow>,
    typing: HashMap<ChannelId, Arc<[UserId]>>,
    /// Since when slow mode holds the viewer back.
    slow: HashMap<ChannelId, Instant>,
    /// The open DMs: their counters count toward the Direct button, not
    /// the server tab.
    dms: HashSet<ChannelId>,
    /// The threads known, with their parent, `None` for an archived one.
    threads: HashMap<ChannelId, Option<ChannelId>>,
    /// Moves with the counters.
    counts: Revision,
}

/// What stays out of the badges for one conversation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Quiet {
    /// Muted: only mentions count.
    pub muted: bool,
    /// Its level is "nothing": a channel's mentions do not count either.
    pub nothing: bool,
    /// A voice channel: its row draws only the mentions in its chat, so the
    /// server's dot, which has no row to lead to, leaves the rest out.
    pub voice: bool,
}

/// One session's unread state, as its badges show it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UnreadCounts {
    /// A channel has unread messages (the server tab's dot).
    pub unread: bool,
    /// Mentions in the channels (the server tab's count).
    pub mentions: u32,
    /// An open DM has something waiting (the Direct button's dot).
    pub dm_unread: bool,
    /// Mentions in the open DMs (the Direct button's count).
    pub dm_mentions: u32,
    /// What the open DMs add to the app's badge: a DM is a person writing
    /// to the user, so each message counts.
    pub direct: u32,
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

    /// The unread state of `session` as its badges show it. `quiet` says
    /// what stays out of them; it is asked only for conversations with
    /// something unread.
    pub fn counts(&self, session: SessionId, quiet: impl Fn(ChannelId) -> Quiet) -> UnreadCounts {
        let mut out = UnreadCounts::default();
        let Some(s) = self.sessions.get(&session) else {
            return out;
        };
        for (channel, row) in &s.unread {
            if row.unread == 0 && row.mentions == 0 {
                continue;
            }
            if let Some(parent) = s.threads.get(channel) {
                // A followed thread adds its mentions, by its parent's level;
                // an archived one shows nowhere, so it adds none.
                if parent.is_some_and(|p| !quiet(p).nothing) {
                    out.mentions = out.mentions.saturating_add(row.mentions);
                }
                continue;
            }
            let quiet = quiet(*channel);
            if s.dms.contains(channel) {
                // A mute never hides a mention, and a level is for channels.
                let waiting = if quiet.muted {
                    row.mentions
                } else {
                    row.unread
                };
                out.dm_unread |= waiting > 0;
                out.dm_mentions = out.dm_mentions.saturating_add(row.mentions);
                out.direct = out.direct.saturating_add(waiting);
            } else {
                out.unread |= row.unread > 0 && !quiet.muted && !quiet.voice;
                if !quiet.nothing {
                    out.mentions = out.mentions.saturating_add(row.mentions);
                }
            }
        }
        out
    }

    /// Changes with every unread counter change, never with typing or a read
    /// pointer.
    pub fn unread_rev(&self) -> u64 {
        self.unread_rev
    }

    /// [`Self::unread_rev`] of `session` alone.
    pub fn counts_rev(&self, session: SessionId) -> Revision {
        let s = self.sessions.get(&session);
        s.map_or_else(Revision::default, |s| s.counts)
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

    /// Applies `delta`; returns whether anything changed that shows. A read
    /// pointer that moved alone is kept, and does not.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        if self.ended.contains(&session) {
            return false;
        }
        match &delta.kind {
            DeltaKind::UnreadChanged { channel, unread } => {
                let s = self.sessions.entry(session).or_default();
                let before = s.unread.insert(*channel, *unread);
                // Each message moves the read pointers of a channel that is
                // being read, and nobody draws those.
                let counts = |r: UnreadRow| (r.unread, r.mentions);
                let moved = before.map_or((0, 0), counts) != counts(*unread);
                if moved {
                    s.counts.bump();
                    self.unread_rev += 1;
                }
                // A conversation that opened before its counters were known
                // waits for the first ones.
                moved || before.is_none()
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
                s.counts.bump();
                self.unread_rev += 1;
                true
            }
            DeltaKind::ThreadsChanged { threads } => {
                let s = self.sessions.entry(session).or_default();
                let next: HashMap<_, _> = threads
                    .iter()
                    .map(|t| (t.id, (!t.archived).then_some(t.parent)))
                    .collect();
                if next == s.threads {
                    return false;
                }
                // A deleted thread's counters go with it.
                s.unread
                    .retain(|c, _| next.contains_key(c) || !s.threads.contains_key(c));
                s.threads = next;
                s.counts.bump();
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
                    s.counts.bump();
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
mod tests;
