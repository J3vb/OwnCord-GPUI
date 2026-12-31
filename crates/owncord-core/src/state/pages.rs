//! History pages: older and newer reads, and releasing the history afterwards.

use super::sends::echo_rows;
use super::*;
use crate::delta::{DeltaKind, HistoryEdge, WindowKey};
use crate::rows::{MessageKey, MessageRow};
use owncord_proto::MessageId;
use owncord_proto::payloads::MessagePage;
use std::sync::Arc;

/// Which end of a window a history page extends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageDir {
    /// Older history, above the first row (`before`).
    Older,
    /// Newer history, below the last row (`after`), while detached.
    Newer,
}

/// A started history page read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageTicket {
    /// The window.
    pub window: WindowKey,
    /// Its page generation when the read started.
    pub generation: u64,
    /// Which end.
    pub dir: PageDir,
    /// The page starts past this id.
    pub from: MessageId,
    /// The threads' live-change count when the read started.
    pub threads_from: u64,
    /// The newest message the unread counter had heard of at the start.
    pub heard: Option<MessageId>,
}

/// What [`DomainState::finish_page`] asks of the session.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PageOutcome {
    /// The deltas.
    pub deltas: Vec<DeltaKind>,
    /// The window reattached but live rows were lost while detached: start a
    /// revalidation.
    pub revalidate: bool,
}

impl DomainState {
    /// Starts a history page for `dir` of `w`: `None` (and no deltas) when
    /// that end has nothing to load, a page or revalidation of the window is
    /// already running, or the window is empty. One page per window at a
    /// time, so the two ends never race over the cap.
    pub fn begin_page(
        &mut self,
        w: WindowKey,
        dir: PageDir,
    ) -> Option<(PageTicket, Vec<DeltaKind>)> {
        let win = self.windows.get_mut(&w)?;
        let busy =
            win.fetching || win.older == HistoryEdge::Loading || win.newer == HistoryEdge::Loading;
        let edge = match dir {
            PageDir::Older => win.older,
            PageDir::Newer => win.newer,
        };
        if busy || !matches!(edge, HistoryEdge::More | HistoryEdge::Failed) {
            return None;
        }
        let from = match dir {
            PageDir::Older => {
                let first = *win.rows.keys().next()?;
                win.cursor_older.map_or(first, |c| c.min(first))
            }
            PageDir::Newer => {
                let last = *win.rows.keys().next_back()?;
                win.cursor_newer.map_or(last, |c| c.max(last))
            }
        };
        match dir {
            PageDir::Older => win.older = HistoryEdge::Loading,
            PageDir::Newer => win.newer = HistoryEdge::Loading,
        }
        self.page_seq = self.page_seq.wrapping_add(1);
        win.page_gen = self.page_seq;
        win.page_edits_from = win.edit_seq;
        let ticket = PageTicket {
            window: w,
            generation: win.page_gen,
            dir,
            from,
            threads_from: self.threads.mark(),
            heard: self.read.last_message(w.0),
        };
        Some((ticket, vec![win.edges(w)]))
    }

    /// Applies a history page. A page for an older generation (a
    /// revalidation ran meanwhile) or a window that is gone is dropped.
    /// Older rows go above the first row and may push the newest rows out
    /// (the window detaches); newer rows go below the last and push the
    /// oldest out; a newer page that reaches the end reattaches the window
    /// and merges the live rows held meanwhile.
    pub fn finish_page(
        &mut self,
        ticket: PageTicket,
        page: Result<&MessagePage, ()>,
    ) -> PageOutcome {
        let clock_offset_ms = self.clock_offset_ms;
        let w = ticket.window;
        let threads = &self.threads;
        let Some(win) = self.windows.get_mut(&w) else {
            return PageOutcome::default();
        };
        let edge = match ticket.dir {
            PageDir::Older => &mut win.older,
            PageDir::Newer => &mut win.newer,
        };
        if win.page_gen != ticket.generation || *edge != HistoryEdge::Loading {
            return PageOutcome::default();
        }
        let Ok(page) = page else {
            *edge = HistoryEdge::Failed;
            return PageOutcome {
                deltas: vec![win.edges(w)],
                revalidate: false,
            };
        };
        // Only rows past the end the page extends, new to the window and not
        // deleted meanwhile (the contract of MessagesPrepended).
        let bound = match ticket.dir {
            PageDir::Older => win.rows.keys().next().copied(),
            PageDir::Newer => win.rows.keys().next_back().copied(),
        };
        let mut fresh: Vec<Arc<MessageRow>> = page
            .messages
            .iter()
            .filter(|m| m.channel_id == w.0)
            .filter(|m| match (ticket.dir, bound) {
                (PageDir::Older, Some(b)) => m.id < b,
                (PageDir::Newer, Some(b)) => m.id > b,
                (_, None) => true,
            })
            .filter(|m| !win.recent_deletes.contains(&m.id))
            .map(|m| {
                let row = MessageRow::on_our_clock(m, clock_offset_ms);
                let mut row = win.with_edits_since(win.page_edits_from, row);
                row.thread = threads.starter_link(m.id, row.thread);
                Arc::new(row)
            })
            .collect();
        fresh.sort_by_key(|r| r.server_id());
        fresh.dedup_by_key(|r| r.server_id());
        match ticket.dir {
            PageDir::Older => {
                win.cursor_older = page.ids().min().or(win.cursor_older);
            }
            PageDir::Newer => {
                win.cursor_newer = page.ids().max().or(win.cursor_newer);
            }
        }
        let from = win.page_edits_from;
        win.note_rechecks(from, fresh.iter().filter_map(|r| r.server_id()));
        for r in &fresh {
            if let Some(id) = r.server_id() {
                win.rows.insert(id, Arc::clone(r));
            }
        }
        let mut deltas = Vec::new();
        let mut revalidate = false;
        match ticket.dir {
            PageDir::Older => {
                win.history = true;
                win.older = HistoryEdge::past(page.has_more);
                let mut gone = Vec::new();
                while win.rows.len() > win.cap() {
                    if let Some((id, _)) = win.rows.pop_last() {
                        gone.push(MessageKey::Server(id));
                    }
                }
                if !gone.is_empty() {
                    win.cursor_newer = None;
                }
                if !gone.is_empty() && !win.detached() {
                    win.newer = HistoryEdge::More;
                    win.held_live.clear();
                    win.held_dropped = None;
                }
                if !fresh.is_empty() {
                    deltas.push(DeltaKind::MessagesPrepended {
                        window: w,
                        rows: fresh,
                    });
                }
                if !gone.is_empty() {
                    gone.reverse();
                    deltas.push(DeltaKind::MessagesUnloaded {
                        window: w,
                        keys: gone,
                    });
                }
            }
            PageDir::Newer => {
                let mut rows = fresh;
                if page.has_more {
                    win.newer = HistoryEdge::More;
                } else {
                    // Reattached: live rows held meanwhile follow the page.
                    // Held rows newer than the page that were dropped would
                    // leave a hole before the rest: all go, and a
                    // revalidation reads on from the page's last row.
                    win.newer = HistoryEdge::End;
                    win.anchor = None;
                    win.jump_owed = false;
                    let last = win.rows.keys().next_back().copied();
                    let held = std::mem::take(&mut win.held_live);
                    if (win.held_dropped.take()).is_some_and(|d| last.is_none_or(|l| d > l)) {
                        win.broken_above(last);
                        revalidate = true;
                    } else {
                        for (id, r) in held {
                            if last.is_none_or(|l| id > l) {
                                win.rows.insert(id, Arc::clone(&r));
                                rows.push(r);
                            }
                        }
                    }
                }
                if !page.has_more && !revalidate {
                    let me = (self.me.as_ref()).filter(|_| !win.dm && !self.dms.contains(w.0));
                    let (read, last) = (&mut self.read, win.newest());
                    deltas.extend(Self::end_was_read(read, me, w, win, ticket.heard, last));
                }
                let gone = win.evict_oldest();
                if !rows.is_empty() {
                    // Unsent messages stay below what the page brings.
                    let unsent = echo_rows(&self.outbox, self.me.as_ref(), w);
                    deltas.extend(unsent.iter().map(|r| DeltaKind::MessageRemoved {
                        window: w,
                        key: r.key,
                    }));
                    rows.extend(unsent);
                    deltas.push(DeltaKind::MessagesAppended { window: w, rows });
                }
                if !gone.is_empty() {
                    deltas.push(DeltaKind::MessagesUnloaded {
                        window: w,
                        keys: gone,
                    });
                }
            }
        }
        deltas.push(win.edges(w));
        // A window back on the live tail reads on.
        deltas.extend(self.read_sync());
        PageOutcome { deltas, revalidate }
    }

    /// The reader is at the live edge: a window that grew with older pages
    /// trims back to [`RESIDENT_ROWS`] from the top. Nothing while detached
    /// or while a page is in flight.
    pub fn release_history(&mut self, w: WindowKey) -> Vec<DeltaKind> {
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if !win.history || win.detached() || win.older == HistoryEdge::Loading {
            return Vec::new();
        }
        win.history = false;
        let was = win.older;
        let keys = win.evict_oldest();
        let mut out = Vec::new();
        if !keys.is_empty() {
            out.push(DeltaKind::MessagesUnloaded { window: w, keys });
        }
        if win.older != was {
            out.push(win.edges(w));
        }
        out
    }
}
