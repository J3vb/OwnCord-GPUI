//! What a `Window` does to its own rows: the cap and eviction, the edges, and the
//! edits and deletes it remembers.

use super::*;
use crate::delta::{DeltaKind, HistoryEdge, WindowKey};
use crate::rows::{
    MAX_ROW_ATTACHMENTS, MAX_ROW_MENTIONS, Mentions, MessageKey, MessageRow, capped,
};
use owncord_proto::MessageId;
use owncord_proto::payloads::{ChatEdited, MessageLinkPreviews, PollUpdate};
use std::sync::Arc;

impl Window {
    pub(super) fn cap(&self) -> usize {
        if self.history {
            HISTORY_ROWS
        } else {
            RESIDENT_ROWS
        }
    }

    pub(super) fn detached(&self) -> bool {
        self.newer != HistoryEdge::End
    }

    pub(super) fn edges(&self, w: WindowKey) -> DeltaKind {
        DeltaKind::HistoryChanged {
            window: w,
            older: self.older,
            newer: self.newer,
        }
    }

    /// Unloads the oldest rows past the cap; the older edge becomes `More`.
    /// Nothing while an older page is in flight: the window runs over the
    /// cap until it lands (it trims from the newest end then), so live rows
    /// never cancel the page.
    pub(super) fn evict_oldest(&mut self) -> Vec<MessageKey> {
        let mut gone = Vec::new();
        if self.older == HistoryEdge::Loading {
            return gone;
        }
        while self.rows.len() > self.cap() {
            if let Some((id, _)) = self.rows.pop_first() {
                gone.push(MessageKey::Server(id));
            }
        }
        if !gone.is_empty() {
            self.older = HistoryEdge::More;
            self.cursor_older = None;
        }
        gone
    }

    pub(super) fn remember_delete(&mut self, id: MessageId) {
        if self.recent_deletes.len() >= RECENT_DELETES {
            self.recent_deletes.pop_front();
        }
        self.recent_deletes.push_back(id);
    }

    pub(super) fn remember(&mut self, change: RecentChange) {
        if self.recent_edits.len() >= RECENT_EDITS {
            self.recent_edits.pop_front();
        }
        self.recent_edits.push_back((self.edit_seq, change));
        self.edit_seq = self.edit_seq.wrapping_add(1);
    }

    /// The row as the edits numbered `from` or later leave it.
    pub(super) fn with_edits_since(&self, from: u64, row: MessageRow) -> MessageRow {
        let Some(id) = row.server_id() else {
            return row;
        };
        let mut row = row;
        let parent = row.reply.as_ref().map(|r| r.id);
        for (_, c) in self.recent_edits.iter().filter(|(n, _)| *n >= from) {
            if c.message_id() == id {
                c.apply(&mut row);
            } else if Some(c.message_id()) == parent
                && let RecentChange::Edit(e) = c
            {
                row.refresh_reply(e.message_id, &e.content);
            }
        }
        self.redact_deleted_parent(&mut row);
        self.keep_newer_poll(id, &mut row);
        self.with_marks_since(from, row)
    }

    /// Puts a row of a REST page in. Such rows carry no `client_message_id`: a
    /// row the live path already reconciled keeps its own.
    pub(super) fn put_read(&mut self, id: MessageId, mut row: MessageRow) {
        let old = self.rows.get(&id);
        if let Some(old) = old.filter(|_| row.client_message_id.is_none()) {
            row.client_message_id = old.client_message_id;
        }
        if old.is_none_or(|old| **old != row) {
            self.rows.insert(id, Arc::new(row));
        }
    }

    /// Takes the snippet out of a row whose parent is known to be deleted.
    pub(super) fn redact_deleted_parent(&self, row: &mut MessageRow) {
        if let Some(parent) = row.reply.as_ref().map(|r| r.id)
            && self.recent_deletes.contains(&parent)
        {
            row.redact_reply(parent);
        }
    }
}

/// An edit or a link card frame, kept to re-apply to a page read that
/// started before it arrived.
#[derive(Debug)]
pub(super) enum RecentChange {
    Edit(Arc<ChatEdited>),
    Cards(Arc<MessageLinkPreviews>),
    /// The flag: the viewer is the voter.
    Poll(Arc<PollUpdate>, bool),
}

impl RecentChange {
    fn message_id(&self) -> MessageId {
        match self {
            Self::Edit(e) => e.message_id,
            Self::Cards(c) => c.message_id,
            Self::Poll(u, _) => u.message_id,
        }
    }

    fn apply(&self, row: &mut MessageRow) {
        match self {
            Self::Edit(e) => edit_row(row, e),
            Self::Cards(c) => {
                row.link_cards.offer(&c.content_version, &c.link_previews);
            }
            Self::Poll(u, mine) => {
                polls::update_row(row, u, *mine);
            }
        }
    }
}

/// Applies `chat_edited` to a row.
pub(super) fn edit_row(row: &mut MessageRow, e: &ChatEdited) {
    row.set_content(&e.content);
    row.mentions = Mentions {
        everyone: e.mentions_everyone,
        here: e.mentions_here,
        users: capped(&e.mentions, MAX_ROW_MENTIONS),
        roles: capped(&e.mention_roles, MAX_ROW_MENTIONS),
    };
    row.edited_at = e.edited_at.as_ref().map(|t| Arc::from(t.0.as_str()));
    if let Some(list) = &e.attachments {
        row.attachments = capped(list, MAX_ROW_ATTACHMENTS);
    }
    if let Some(call) = &e.call {
        row.call = Some(Arc::new(call.clone()));
    }
}

impl Window {
    /// Delivered rows, oldest first.
    pub fn rows(&self) -> impl Iterator<Item = &Arc<MessageRow>> {
        self.rows.values()
    }

    /// Whether the window is stale.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// The newest known id.
    pub fn newest(&self) -> Option<MessageId> {
        self.rows.keys().next_back().copied()
    }

    /// Whether the rows reach the newest message and miss none.
    pub(super) fn vouches(&self) -> bool {
        !self.stale && !self.detached() && self.coverage == Coverage::Whole
    }

    /// Frames stop arriving: what is complete now ends at the newest row.
    pub(super) fn interrupt(&mut self) {
        if self.coverage == Coverage::Whole {
            self.coverage = self.newest().map_or(Coverage::Never, Coverage::Through);
        }
    }

    /// Rows above `id` are known to be missing: the window is complete only
    /// up to it until a read lands.
    pub(super) fn broken_above(&mut self, id: Option<MessageId>) {
        let at = id.map_or(Coverage::Never, Coverage::Through);
        let known = match self.coverage {
            Coverage::Whole => true,
            Coverage::Through(held) => id.is_none_or(|i| i < held),
            Coverage::Never => false,
        };
        if known {
            self.coverage = at;
        }
    }

    /// Notes a message these rows should hold, judged by `take_behind`.
    pub(super) fn hint(&mut self, message: MessageId) {
        self.hinted.insert(message);
        while self.hinted.len() > MAX_HINTS {
            self.hinted.pop_first();
        }
    }

    /// Where a revalidation starts filling the gap to the newest page.
    pub(super) fn gap_from(&self) -> Option<MessageId> {
        match self.coverage {
            Coverage::Whole => self.newest(),
            Coverage::Through(id) => Some(id),
            Coverage::Never => None,
        }
    }
}
