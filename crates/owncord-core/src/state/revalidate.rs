//! Revalidating a window against the newest page: begin, finish and fail a read.

use super::*;
use crate::delta::{DeltaKind, HistoryEdge, Rev, WindowKey};
use crate::rows::MessageRow;
use owncord_proto::MessageId;
use owncord_proto::payloads::{ChatMessage, MessagePage};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A started revalidation: fetch this window's history for `generation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchTicket {
    /// The window.
    pub window: WindowKey,
    /// A second read of a window already shown: it says nothing when it
    /// brings nothing new.
    pub repeat: bool,
    /// Its generation when the fetch started.
    pub generation: u64,
    /// Read the history around this message instead of the newest page
    /// (a jump, `messages/around`).
    pub anchor: Option<MessageId>,
    /// The threads' live-change count when the fetch started.
    pub threads_from: u64,
    /// The newest message the window is complete up to: the fetch reads on
    /// from it until it meets the newest page.
    pub gap_from: Option<MessageId>,
    /// Read older pages down to this message instead of filling the gap:
    /// changes to the held rows may have been missed.
    pub recheck_from: Option<MessageId>,
    /// How many rows are held, for how far such a read may go.
    pub held: usize,
    /// The newest row held when the fetch started: one the fetched pages
    /// end below was deleted.
    pub held_to: Option<MessageId>,
    /// The newest message the unread counter had heard of at the start.
    pub heard: Option<MessageId>,
}

impl DomainState {
    /// Starts a revalidation of `w`: bumps its generation. `None` when the
    /// window is not open.
    pub fn begin_fetch(&mut self, w: WindowKey) -> Option<FetchTicket> {
        let win = self.windows.get_mut(&w)?;
        // From a counter shared by all windows: a reply for a window that
        // was closed and opened again never matches the new one.
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        win.fetch_gen = self.fetch_seq;
        win.fetching = true;
        win.deleted_during_fetch.clear();
        win.fetch_edits_from = win.edit_seq;
        // A page in flight would land on rows the revalidation replaces.
        self.page_seq = self.page_seq.wrapping_add(1);
        win.page_gen = self.page_seq;
        win.cursor_older = None;
        win.cursor_newer = None;
        let failed = win.rows.is_empty() && win.older == HistoryEdge::Failed;
        if win.older == HistoryEdge::Loading || failed {
            win.older = HistoryEdge::More;
        }
        if win.newer == HistoryEdge::Loading {
            win.newer = HistoryEdge::More;
        }
        // A detached window without a jump is replaced by the newest page.
        let replaced = win.detached() && win.anchor.is_none();
        Some(FetchTicket {
            heard: self.read.last_message(w.0),
            window: w,
            repeat: false,
            generation: win.fetch_gen,
            anchor: win.anchor,
            threads_from: self.threads.mark(),
            gap_from: win.gap_from().filter(|_| !replaced),
            recheck_from: win
                .unseen_changes
                .then(|| win.rows.keys().next().copied())
                .flatten()
                .filter(|_| !replaced),
            held: win.rows.len(),
            held_to: win.newest(),
        })
    }

    /// Merges a revalidation result: fetched rows are added or replace
    /// resident ones; resident rows inside the fetched id range that the
    /// server no longer lists are removed (deletes missed while stale);
    /// deletes seen during the fetch stay deleted. When `contiguous` is
    /// false the pages do not reach the resident rows (more was missed than
    /// one revalidation reads), so the rows up to the newest fetched id are
    /// replaced by the pages; rows newer than the pages (delivered live
    /// while the fetch ran) stay. History rows carry no
    /// `client_message_id` (REST omits it), so outbox echoes are reconciled
    /// by `chat_send_ok` and the `chat_message` broadcast alone. Emits one
    /// `WindowSnapshot` (outbox echoes included) with the new freshness.
    pub fn finish_fetch(
        &mut self,
        ticket: FetchTicket,
        pages: &[MessagePage],
        contiguous: bool,
        live: bool,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let threads = &self.threads;
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return Vec::new();
        };
        if win.fetch_gen != ticket.generation || !win.fetching {
            return Vec::new();
        }
        let before = (ticket.repeat).then(|| (win.rows.clone(), win.older, win.newer, win.stale));
        win.fetching = false;
        win.needs_fetch = false;
        // A detached window jumps to the present: its rows do not reach the
        // newest page, and history around the reader is phase 2 (4.8).
        let contiguous = contiguous && !win.detached();
        let mut held = BTreeMap::new();
        let mut held_dropped = None;
        if win.detached() {
            win.rows.clear();
            win.history = false;
            win.newer = HistoryEdge::End;
            held = std::mem::take(&mut win.held_live);
            held_dropped = win.held_dropped.take();
        }
        let fetched: Vec<&ChatMessage> = pages
            .iter()
            .flat_map(|p| p.messages.iter())
            .filter(|m| m.channel_id == ticket.window.0)
            .collect();
        let mut reread = false;
        // Unreadable messages are listed too: a row held for one stays.
        let listed: BTreeSet<MessageId> = pages.iter().flat_map(MessagePage::ids).collect();
        if let (Some(&lo), Some(&hi)) = (listed.first(), listed.last()) {
            // A gap: everything up to the newest fetched row is replaced,
            // and so are older rows when nothing vouches for them. Rows
            // above the pages stay when they arrived during the read.
            let keep_below = contiguous && !win.unseen_changes && win.coverage != Coverage::Never;
            reread = contiguous && !keep_below;
            win.rows.retain(|id, _| {
                (keep_below && *id < lo)
                    || (*id > hi && ticket.held_to.is_none_or(|held| *id > held))
                    || listed.contains(id)
            });
        } else if !contiguous {
            win.rows.clear();
        } else if pages.first().is_some_and(|p| !p.has_more) {
            // The conversation is empty: only rows that arrived during the
            // read are left.
            win.rows
                .retain(|id, _| ticket.held_to.is_none_or(|held| *id > held));
            win.older = HistoryEdge::End;
        }
        let newest_fetched = listed.last().copied();
        let from = win.fetch_edits_from;
        win.note_rechecks(from, fetched.iter().map(|m| m.id));
        for m in fetched {
            if win.deleted_during_fetch.contains(&m.id) {
                continue;
            }
            let mut row = win.with_edits_since(win.fetch_edits_from, MessageRow::from_wire(m));
            row.thread = threads.starter_link(m.id, row.thread);
            // REST rows carry no `client_message_id`: a row the live path
            // already reconciled keeps its own.
            if row.client_message_id.is_none()
                && let Some(old) = win.rows.get(&m.id)
            {
                row.client_message_id = old.client_message_id;
            }
            match win.rows.get(&m.id) {
                Some(old) if **old == row => {}
                _ => {
                    win.rows.insert(m.id, Arc::new(row));
                }
            }
        }
        if !contiguous {
            // The rows are the pages now; the newest page says what is above.
            let more = pages.first().is_none_or(|p| p.has_more);
            win.history = false;
            win.older = if more {
                HistoryEdge::More
            } else {
                HistoryEdge::End
            };
        } else if reread {
            // Nothing below the pages is kept, and such a read pages only
            // downwards: its last page says what is above the rows.
            win.older = if pages.last().is_none_or(|p| p.has_more) {
                HistoryEdge::More
            } else {
                HistoryEdge::End
            };
        } else if win.rows.len() <= pages.first().map_or(0, |p| p.messages.len())
            && pages.first().is_some_and(|p| !p.has_more)
        {
            win.older = HistoryEdge::End;
        }
        // Live rows held while detached that are newer than the pages (they
        // arrived while the read ran, the user's own send included) follow
        // them. If held rows newer than the pages were dropped, the ones
        // after them would leave a hole: they go too, and the next
        // revalidation reads them.
        let lost_above = held_dropped.is_some_and(|d| newest_fetched.is_none_or(|n| d > n));
        if !lost_above {
            for (id, r) in held {
                if newest_fetched.is_none_or(|n| id > n) && !win.deleted_during_fetch.contains(&id)
                {
                    win.rows.insert(id, r);
                }
            }
        }
        win.evict_oldest();
        win.deleted_during_fetch.clear();
        win.stale = !live;
        win.unseen_changes = !live;
        win.coverage = match newest_fetched {
            _ if live && !lost_above => Coverage::Whole,
            Some(n) => Coverage::Through(n),
            None => Coverage::Never,
        };
        let edges = win.edges(ticket.window);
        let unchanged = before.is_some_and(|(rows, older, newer, stale)| {
            (older, newer, stale) == (win.older, win.newer, win.stale) && rows == win.rows
        });
        // The newest message heard of before the read is not in the newest
        // page: it was deleted.
        if let Some(heard) = ticket.heard
            && live
            && win.newer == HistoryEdge::End
            && !pages.is_empty()
            && newest_fetched.is_none_or(|n| heard > n)
        {
            self.read.gone(ticket.window.0, heard);
        }
        let mut out = Vec::new();
        if !unchanged {
            out.extend([self.snapshot(ticket.window, rev), edges]);
        }
        out.extend(self.read_sync());
        out
    }

    /// The fetch failed: the window stays as it is (stale when not live).
    /// While `online`, a window without rows says so at its older end, where
    /// the reader can ask again; offline, the reconnect reads it.
    pub fn fail_fetch(&mut self, ticket: FetchTicket, online: bool) -> Option<DeltaKind> {
        let win = self
            .windows
            .get_mut(&ticket.window)
            .filter(|win| win.fetch_gen == ticket.generation)?;
        win.fetching = false;
        if !online || !win.rows.is_empty() {
            return None;
        }
        win.older = HistoryEdge::Failed;
        Some(win.edges(ticket.window))
    }
}
