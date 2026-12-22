//! The viewer's open DMs (protocol.md "Direct Messages"): `ready.dm_channels`
//! and `GET /api/v1/dms` replace the list, `dm_channel_open` replaces one
//! summary, `dm_channel_close` removes one, and live messages move a DM's
//! last line. Unread counters live in the read tracker like a channel's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use owncord_proto::payloads::{ChatEdited, ChatMessage, DmSummary, UserUpdate};
use owncord_proto::{ChannelId, MessageId};

use crate::rows::{DmPeer, DmRow, UnreadRow};

/// The most deleted message ids held per DM.
const MAX_DELETED: usize = 128;

/// A summary's unread counters.
pub fn unread_of(s: &DmSummary) -> UnreadRow {
    UnreadRow {
        unread: s.unread_count,
        mentions: s.mention_count,
        last_read: s.last_read_message_id,
        last_message: s.last_message_id,
    }
}

/// What a list replace changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DmDiff {
    /// DMs no longer open.
    pub removed: Vec<ChannelId>,
    /// DMs new to the list.
    pub added: Vec<ChannelId>,
    /// Any row changed, was added or removed.
    pub changed: bool,
}

/// The open DMs of one session.
#[derive(Debug, Default)]
pub struct DmState {
    rows: BTreeMap<ChannelId, Arc<DmRow>>,
    /// Closes so far, and the count at each DM's latest close.
    closes: u64,
    closed_at: BTreeMap<ChannelId, u64>,
    /// The close count at the latest whole list (`ready`): it stands in
    /// for a close of every DM, since a read begun before it is older than
    /// the list and may name a DM the list left out.
    replaced_at: u64,
    /// `dm_channel_open` frames so far, and the count at each DM's latest.
    opens: u64,
    opened_at: BTreeMap<ChannelId, u64>,
    /// Messages deleted since the latest whole list: a summary read before
    /// the delete must not show one again.
    deleted: BTreeMap<ChannelId, BTreeSet<MessageId>>,
}

/// Most recent first: newest message id, then newest channel. A DM with no
/// message yet sorts below every DM with one.
fn order(a: &DmRow, b: &DmRow) -> std::cmp::Ordering {
    let key = |r: &DmRow| r.last_message.map_or(0, MessageId::get);
    key(b).cmp(&key(a)).then_with(|| b.id.cmp(&a.id))
}

impl DmState {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `channel` is an open DM.
    pub fn contains(&self, channel: ChannelId) -> bool {
        self.rows.contains_key(&channel)
    }

    /// One DM's row.
    pub fn get(&self, channel: ChannelId) -> Option<&Arc<DmRow>> {
        self.rows.get(&channel)
    }

    /// Every open DM, most recent first.
    pub fn list(&self) -> Arc<[Arc<DmRow>]> {
        let mut rows: Vec<Arc<DmRow>> = self.rows.values().cloned().collect();
        rows.sort_by(|a, b| order(a, b));
        rows.into()
    }

    /// Replaces the whole list (`ready`, `GET /dms`). Unchanged rows keep
    /// their `Arc`.
    pub fn replace(&mut self, list: &[DmSummary]) -> DmDiff {
        self.closes += 1;
        self.replaced_at = self.closes;
        self.deleted.clear();
        let mut next = BTreeMap::new();
        for s in list {
            let row = DmRow::from_wire(s);
            let kept = match self.rows.get(&s.channel_id) {
                Some(old) if **old == row => Arc::clone(old),
                _ => Arc::new(row),
            };
            next.insert(s.channel_id, kept);
        }
        let removed: Vec<ChannelId> = self
            .rows
            .keys()
            .filter(|c| !next.contains_key(c))
            .copied()
            .collect();
        let added: Vec<ChannelId> = next
            .keys()
            .filter(|c| !self.rows.contains_key(c))
            .copied()
            .collect();
        let changed = !removed.is_empty()
            || !added.is_empty()
            || next
                .iter()
                .any(|(c, row)| self.rows.get(c).is_none_or(|old| !Arc::ptr_eq(old, row)));
        self.rows = next;
        DmDiff {
            removed,
            added,
            changed,
        }
    }

    /// `dm_channel_open`: replaces or adds one summary. Returns `(changed,
    /// added)`. A summary older than a live message already applied keeps
    /// that message as the last line, unless it was deleted since.
    pub fn open(&mut self, s: &DmSummary) -> (bool, bool) {
        let mut row = DmRow::from_wire(s);
        if self.is_deleted(s.channel_id, row.last_message) {
            row = row.without_preview();
        }
        let old = self.rows.get(&s.channel_id);
        if let Some(old) = old
            && old.last_message > row.last_message
            && !self.is_deleted(s.channel_id, old.last_message)
        {
            row.last_message = old.last_message;
            row.preview = Arc::clone(&old.preview);
            row.last_at = Arc::clone(&old.last_at);
        }
        if old.is_some_and(|o| **o == row) {
            return (false, false);
        }
        let added = old.is_none();
        self.rows.insert(s.channel_id, Arc::new(row));
        (true, added)
    }

    /// `dm_channel_close`: whether the DM was open.
    pub fn close(&mut self, channel: ChannelId) -> bool {
        self.closes += 1;
        self.closed_at.insert(channel, self.closes);
        self.rows.remove(&channel).is_some()
    }

    /// The number of closes so far.
    pub fn closes(&self) -> u64 {
        self.closes
    }

    /// Whether `channel` closed, or a whole list replaced every DM, after
    /// the close count was `before`.
    pub fn closed_since(&self, channel: ChannelId, before: u64) -> bool {
        self.replaced_at > before || self.closed_at.get(&channel).is_some_and(|at| *at > before)
    }

    /// A `dm_channel_open` frame arrived for `channel`.
    pub fn note_frame(&mut self, channel: ChannelId) {
        self.opens += 1;
        self.opened_at.insert(channel, self.opens);
    }

    /// The number of `dm_channel_open` frames so far.
    pub fn opens(&self) -> u64 {
        self.opens
    }

    /// Whether a `dm_channel_open` for `channel` arrived after the frame
    /// count was `before`.
    pub fn opened_since(&self, channel: ChannelId, before: u64) -> bool {
        self.opened_at.get(&channel).is_some_and(|at| *at > before)
    }

    fn is_deleted(&self, channel: ChannelId, message: Option<MessageId>) -> bool {
        message.is_some_and(|m| {
            self.deleted
                .get(&channel)
                .is_some_and(|gone| gone.contains(&m))
        })
    }

    /// A message was deleted: blanks the last line when it was this one and
    /// returns whether it did.
    pub fn deleted(&mut self, channel: ChannelId, message: MessageId) -> bool {
        let Some(row) = self.rows.get_mut(&channel) else {
            return false;
        };
        let gone = self.deleted.entry(channel).or_default();
        gone.insert(message);
        if gone.len() > MAX_DELETED {
            gone.pop_first();
        }
        if row.last_message != Some(message) {
            return false;
        }
        *row = Arc::new(row.without_preview());
        true
    }

    /// A changed name or picture reaches every DM the user is in.
    pub fn user_update(&mut self, u: &UserUpdate) -> bool {
        let mut changed = false;
        for row in self.rows.values_mut() {
            let peers: Vec<DmPeer> = row
                .peers
                .iter()
                .map(|p| {
                    let mut p = p.clone();
                    if p.id == u.user_id {
                        p.username = Arc::from(u.username.as_str());
                        if let Some(name) = &u.display_name {
                            p.display_name = Arc::from(name.as_deref().unwrap_or_default());
                        }
                        if let Some(avatar) = &u.avatar {
                            p.avatar = Arc::from(avatar.as_deref().unwrap_or_default());
                        }
                    }
                    p
                })
                .collect();
            if *peers != *row.peers {
                let mut next = (**row).clone();
                next.peers = peers.into();
                *row = Arc::new(next);
                changed = true;
            }
        }
        changed
    }

    /// A live message: a newer one becomes the DM's last line.
    pub fn message(&mut self, m: &ChatMessage) -> bool {
        if self.is_deleted(m.channel_id, Some(m.id)) {
            return false;
        }
        let Some(row) = self.rows.get_mut(&m.channel_id) else {
            return false;
        };
        if row.last_message >= Some(m.id) {
            return false;
        }
        *row = Arc::new(row.with_message(m.id, &m.content, &m.timestamp.0));
        true
    }

    /// An edit of a DM's newest message changes its last line.
    pub fn edited(&mut self, e: &ChatEdited) -> bool {
        let Some(row) = self.rows.get_mut(&e.channel_id) else {
            return false;
        };
        if row.last_message != Some(e.message_id) {
            return false;
        }
        let next = row.with_preview(&e.content);
        if next.preview == row.preview {
            return false;
        }
        *row = Arc::new(next);
        true
    }

    /// Drops everything (the session ended).
    pub fn clear(&mut self) {
        self.rows.clear();
        self.closed_at.clear();
        self.opened_at.clear();
        self.deleted.clear();
    }
}

#[cfg(test)]
mod tests;
