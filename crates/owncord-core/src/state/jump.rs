//! Jump to a message (section 4.8): a window shows the history around one
//! message (`messages/around`), detached from the live tail while newer
//! history exists. The jump is a revalidation that reads around the
//! window's anchor instead of the newest page, so it takes the place of a
//! revalidation in flight, waits offline for the reconnect's revalidation,
//! and a reconnect while detached reads around the anchor again.

use std::sync::Arc;

use owncord_proto::MessageId;
use owncord_proto::payloads::AroundPage;

use super::{Coverage, DomainState, FetchTicket};
use crate::delta::{DeltaKind, HistoryEdge, JumpLanding, Rev, WindowKey};
use crate::rows::MessageRow;

/// What [`DomainState::jump_to`] asks of the session.
#[derive(Debug, PartialEq, Eq)]
pub enum JumpStart {
    /// The window holds the message and nothing will replace its rows: the
    /// answer, to emit now.
    Answered(Vec<DeltaKind>),
    /// The window is open: emit the deltas (reads in flight were dropped,
    /// so no edge stays loading), then start its revalidation, which reads
    /// around the message (when online; offline, the reconnect's
    /// revalidation does).
    Fetch(Vec<DeltaKind>),
    /// The window is not open yet: the jump waits for it to open.
    Pending,
}

/// What [`DomainState::finish_around`] asks of the session.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AroundOutcome {
    /// The deltas.
    pub deltas: Vec<DeltaKind>,
    /// The window reached the live tail but live rows were lost while it
    /// was detached: start a revalidation.
    pub revalidate: bool,
}

impl DomainState {
    /// Jumps `w` to `message`. A later jump replaces an earlier one that has
    /// not landed.
    pub fn jump_to(&mut self, w: WindowKey, message: MessageId) -> JumpStart {
        let Some(win) = self.windows.get_mut(&w) else {
            self.pending_jump = Some((w, message));
            return JumpStart::Pending;
        };
        if self.pending_jump.is_some_and(|(pw, _)| pw == w) {
            self.pending_jump = None;
        }
        // A revalidation in flight or owed replaces the rows: the jump must
        // replace it, even when the rows hold the message now.
        // A page in flight could evict the message once it lands.
        let paging = win.older == HistoryEdge::Loading || win.newer == HistoryEdge::Loading;
        if !win.fetching
            && !paging
            && !win.stale
            && !win.needs_fetch
            && win.rows.contains_key(&message)
        {
            win.anchor = win.detached().then_some(message);
            win.jump_owed = false;
            return JumpStart::Answered(vec![DeltaKind::JumpTarget {
                window: w,
                message,
                landing: JumpLanding::Found,
            }]);
        }
        win.anchor = Some(message);
        win.jump_owed = true;
        JumpStart::Fetch(self.supersede_reads(w).into_iter().collect())
    }

    /// Whether `w` has a jump to read around.
    pub fn has_anchor(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.anchor.is_some())
            || self.pending_jump.is_some_and(|(pw, _)| pw == w)
    }

    /// Forgets `w`'s jump (the reader went to the present). Returns `None`
    /// when there was none, else the deltas to emit: a read around the old
    /// anchor still in flight is dropped.
    pub fn clear_anchor(&mut self, w: WindowKey) -> Option<Vec<DeltaKind>> {
        let pending = self.pending_jump.is_some_and(|(pw, _)| pw == w);
        if pending {
            self.pending_jump = None;
        }
        let held = self.windows.get_mut(&w).is_some_and(|win| {
            win.jump_owed = false;
            win.anchor.take().is_some()
        });
        if held {
            return Some(self.supersede_reads(w).into_iter().collect());
        }
        pending.then(Vec::new)
    }

    /// Drops every read of `w` in flight (the anchor changed): a reply that
    /// lands later, even offline, no longer matches. A dropped revalidation
    /// is owed again; a `Loading` edge goes back to `More`, returned as the
    /// edges delta.
    fn supersede_reads(&mut self, w: WindowKey) -> Option<DeltaKind> {
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        self.page_seq = self.page_seq.wrapping_add(1);
        let win = self.windows.get_mut(&w)?;
        win.fetch_gen = self.fetch_seq;
        win.page_gen = self.page_seq;
        if std::mem::take(&mut win.fetching) {
            win.needs_fetch = true;
        }
        win.cursor_older = None;
        win.cursor_newer = None;
        let mut moved = false;
        for edge in [&mut win.older, &mut win.newer] {
            if *edge == HistoryEdge::Loading {
                *edge = HistoryEdge::More;
                moved = true;
            }
        }
        moved.then(|| win.edges(w))
    }

    /// The read around a window's anchor could not reach the server: the
    /// jump stays owed and the reconnect's revalidation reads around the
    /// anchor again. Returns whether the read was still current.
    pub fn park_around(&mut self, ticket: FetchTicket) -> bool {
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return false;
        };
        if win.fetch_gen != ticket.generation || !win.fetching || win.anchor != ticket.anchor {
            return false;
        }
        win.fetching = false;
        win.needs_fetch = true;
        true
    }

    /// Applies the history read around a window's anchor: it replaces the
    /// rows. While newer history exists the window is detached (live rows
    /// are held); otherwise it is at the live tail, live rows that arrived
    /// while the read ran follow, and the anchor is cleared. Ends with the
    /// jump's answer.
    pub fn finish_around(
        &mut self,
        ticket: FetchTicket,
        page: &AroundPage,
        live: bool,
        rev: Rev,
    ) -> AroundOutcome {
        let clock_offset_ms = self.clock_offset_ms;
        let w = ticket.window;
        let threads = &self.threads;
        let Some(win) = self.windows.get_mut(&w) else {
            return AroundOutcome::default();
        };
        let Some(target) = ticket.anchor else {
            return AroundOutcome::default();
        };
        if win.fetch_gen != ticket.generation || !win.fetching || win.anchor != Some(target) {
            return AroundOutcome::default();
        }
        win.fetching = false;
        win.needs_fetch = false;
        let fetched: Vec<_> = page
            .messages
            .iter()
            .filter(|m| m.channel_id == w.0)
            .filter(|m| !win.deleted_during_fetch.contains(&m.id))
            .filter(|m| !win.recent_deletes.contains(&m.id))
            .collect();
        let newest_fetched = fetched.iter().map(|m| m.id).max();
        // Rows newer than the page: live rows from before or during the
        // read (in the rows while attached, held while detached).
        let mut newer: Vec<(MessageId, Arc<MessageRow>)> = Vec::new();
        let mut revalidate = false;
        if !page.has_more_after {
            let dropped = win.held_dropped.take();
            if dropped.is_some_and(|d| newest_fetched.is_none_or(|n| d > n)) {
                revalidate = true;
            } else {
                let held = std::mem::take(&mut win.held_live);
                let mut kept = std::mem::take(&mut win.rows);
                // A row held before the read and past its end was deleted.
                kept.retain(|id, _| ticket.held_to.is_none_or(|at| *id > at));
                newer = kept
                    .into_iter()
                    .chain(held)
                    .filter(|(id, _)| newest_fetched.is_none_or(|n| *id > n))
                    .filter(|(id, _)| !win.deleted_during_fetch.contains(id))
                    .collect();
            }
        }
        win.rows.clear();
        win.held_live.clear();
        win.held_dropped = None;
        let from = win.fetch_edits_from;
        win.note_rechecks(from, fetched.iter().map(|m| m.id));
        for m in fetched {
            let row = MessageRow::on_our_clock(m, clock_offset_ms);
            let mut row = win.with_edits_since(from, row);
            row.thread = threads.starter_link(m.id, row.thread);
            win.rows.insert(m.id, Arc::new(row));
        }
        win.rows.extend(newer);
        win.history = true;
        win.evict_oldest();
        win.cursor_older = None;
        win.cursor_newer = None;
        win.older = HistoryEdge::past(page.has_more_before);
        win.newer = HistoryEdge::past(page.has_more_after);
        let found = win.rows.contains_key(&target);
        win.anchor = (page.has_more_after && found).then_some(target);
        win.deleted_during_fetch.clear();
        win.stale = !live;
        win.unseen_changes = !live;
        win.coverage = match win.newest() {
            _ if revalidate => newest_fetched.map_or(Coverage::Never, Coverage::Through),
            _ if live => Coverage::Whole,
            Some(n) => Coverage::Through(n),
            None => Coverage::Never,
        };
        let edges = win.edges(w);
        let mut new = None;
        if live && !revalidate {
            let me = (self.me.as_ref()).filter(|_| !win.dm && !self.dms.contains(w.0));
            let (read, last) = (&mut self.read, win.newest());
            new = Self::end_was_read(read, me, w, win, ticket.heard, last);
        }
        let mut deltas = vec![self.snapshot(w, rev), edges];
        deltas.extend(new);
        deltas.extend(self.read_sync());
        if let Some(win) = self.windows.get_mut(&w)
            && std::mem::take(&mut win.jump_owed)
        {
            deltas.push(DeltaKind::JumpTarget {
                window: w,
                message: target,
                landing: if found {
                    JumpLanding::Found
                } else {
                    JumpLanding::Gone
                },
            });
        }
        AroundOutcome { deltas, revalidate }
    }

    /// The read around a window's anchor failed: the jump is answered
    /// (when one is owed) as [`JumpLanding::Gone`] when the server has no
    /// such message, else as failed, and forgotten, and the window stays as
    /// it is. Returns `None` when the read was superseded.
    pub fn fail_around(&mut self, ticket: FetchTicket, gone: bool) -> Option<Vec<DeltaKind>> {
        let target = ticket.anchor?;
        let win = self.windows.get_mut(&ticket.window)?;
        if win.fetch_gen != ticket.generation || !win.fetching || win.anchor != Some(target) {
            return None;
        }
        win.fetching = false;
        win.anchor = None;
        if !std::mem::take(&mut win.jump_owed) {
            // A reconnect's read around the place: the window reads its
            // newest page instead, unannounced.
            return Some(Vec::new());
        }
        Some(vec![DeltaKind::JumpTarget {
            window: ticket.window,
            message: target,
            landing: if gone {
                JumpLanding::Gone
            } else {
                JumpLanding::Failed
            },
        }])
    }
}

#[cfg(test)]
mod tests;
