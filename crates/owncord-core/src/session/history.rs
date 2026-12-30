//! History reads: revalidating open windows and paging through older and newer rows.

use crate::delta::WindowKey;
use crate::history::{HistoryQuery, HistorySource, PAGE_LIMIT};
use crate::session::{BEHIND_READ_AFTER, FETCH_RETRY_DELAYS, LATE_READ_AFTER, MAX_GAP_PAGES, Task};
use crate::state::{FetchTicket, PageDir, PageTicket};
use owncord_proto::ChannelId;
use owncord_proto::payloads::MessagePage;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// The pages one revalidation read.
pub(in crate::session) struct Fetched {
    /// The newest page first, then the `after` pages that fill the gap.
    pub(in crate::session) pages: Vec<MessagePage>,
    /// The pages reach the window's resident rows.
    pub(in crate::session) contiguous: bool,
}

/// What a revalidation read.
pub(in crate::session) enum FetchReply {
    /// The newest page and the gap pages.
    Tail(Fetched),
    /// The history around the window's anchor (a jump).
    Around(owncord_proto::payloads::AroundPage),
}

/// What a history fetch task delivers.
pub(in crate::session) type FetchResult = (FetchTicket, Result<FetchReply, crate::error::ApiError>);

/// What a history page task delivers.
pub(in crate::session) type PageResult = (PageTicket, Result<MessagePage, crate::error::ApiError>);

pub(in crate::session) async fn fetch_window(
    history: &dyn HistorySource,
    channel: ChannelId,
    newest: Option<owncord_proto::MessageId>,
    recheck: Option<(owncord_proto::MessageId, usize)>,
    repeat: bool,
) -> Result<Fetched, crate::error::ApiError> {
    let latest = history.fetch(channel, HistoryQuery::Latest).await?;
    let oldest_in_page = latest.ids().min();
    let has_more = latest.has_more;
    let mut pages = vec![latest];
    let Some(oldest) = oldest_in_page else {
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    };
    if let Some((floor, held_pages)) = recheck {
        // Read down through the held rows, so that edits and deletes reach
        // them. Rows the read does not get to are dropped, so it never
        // leaves a hole, and a failed older page keeps what was read. A
        // repeated read fails with it: the rows held are current but for
        // their reactions. Rows further down than the limit are given up:
        // the newest page alone.
        let (mut before, mut more) = (oldest, has_more);
        let mut left = held_pages + MAX_GAP_PAGES;
        while before > floor && more {
            if left == 0 {
                pages.truncate(1);
                break;
            }
            left -= 1;
            let page = match history.fetch(channel, HistoryQuery::Before(before)).await {
                Ok(page) => page,
                Err(e) if repeat => return Err(e),
                Err(_) => break,
            };
            let Some(min) = page.ids().min() else {
                break;
            };
            (before, more) = (min, page.has_more);
            pages.push(page);
        }
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    }
    // Fill a gap between what we hold and the newest page, at most
    // MAX_GAP_PAGES pages.
    let Some(mut after) = newest else {
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    };
    let mut closed = after >= oldest;
    for _ in 0..MAX_GAP_PAGES {
        if closed {
            break;
        }
        let page = history.fetch(channel, HistoryQuery::After(after)).await?;
        let Some(max) = page.ids().max() else {
            closed = true;
            break;
        };
        closed = !page.has_more || max >= oldest;
        pages.push(page);
        after = max;
    }
    if !closed {
        // More is missing than one revalidation reads: show the newest page
        // alone rather than a window with a hole in it.
        pages.truncate(1);
    }
    Ok(Fetched {
        pages,
        contiguous: closed,
    })
}

impl Task {
    pub(in crate::session) fn start_fetch(&mut self, w: WindowKey) {
        self.fetch(w, false);
    }

    pub(in crate::session) fn fetch(&mut self, w: WindowKey, repeat: bool) {
        let edges = self.domain.history_edges(w);
        let Some(mut ticket) = self.domain.begin_fetch(w) else {
            return;
        };
        ticket.repeat = repeat;
        // New messages can push rows of the first page out of the second
        // one, which is there to bring what changed in them.
        if repeat && ticket.recheck_from.is_none() && ticket.held <= PAGE_LIMIT as usize {
            ticket.recheck_from = self.domain.oldest_row(w);
        }
        // A page in flight is dropped: its `Loading` edge went back.
        if self.domain.history_edges(w) != edges
            && let Some(d) = self.domain.edges_delta(w)
        {
            self.emit(vec![d]);
        }
        let history = Arc::clone(&self.history);
        let tx = self.history_tx.clone();
        let anchor = ticket.anchor;
        let gap_from = ticket.gap_from;
        let recheck = ticket
            .recheck_from
            .map(|floor| (floor, ticket.held.div_ceil(PAGE_LIMIT as usize)));
        let task = self.aux.spawn(async move {
            let read = || async {
                match anchor {
                    Some(m) => history.around(w.0, m).await.map(FetchReply::Around),
                    None => fetch_window(history.as_ref(), w.0, gap_from, recheck, repeat)
                        .await
                        .map(FetchReply::Tail),
                }
            };
            let mut result = read().await;
            for delay in FETCH_RETRY_DELAYS {
                if !result.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                result = read().await;
            }
            // A separate task may wait for room; the session never does.
            let _ = tx.send((ticket, result)).await;
        });
        // The older fetch's result would be ignored: stop it, and the page
        // in flight, whose generation `begin_fetch` just moved on.
        if let Some((_, old)) = self.fetches.insert(w, (ticket.generation, task)) {
            old.abort();
        }
        if let Some((_, page)) = self.pages.remove(&w) {
            page.abort();
        }
    }

    pub(in crate::session) fn read_again_later(&mut self, w: WindowKey) {
        self.read_again_after(w, LATE_READ_AFTER);
    }

    /// Reads `w` again as soon as nothing else is reading or sending there.
    pub(in crate::session) fn read_again_soon(&mut self, w: WindowKey) {
        self.read_again_after(w, Duration::ZERO);
    }

    fn read_again_after(&mut self, w: WindowKey, wait: Duration) {
        self.late_reads.retain(|(k, _)| *k != w);
        self.late_reads.push((w, Instant::now() + wait));
    }

    /// The second reads that are due, for windows still on screen whose first
    /// read landed, and the next try for one that shows rows and could not be
    /// brought up to date, also when they only came live. A read, page or send in flight is left to finish first:
    /// history could name a send before its answer does.
    pub(in crate::session) fn read_late(&mut self) {
        let now = Instant::now();
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.late_reads)
            .into_iter()
            .partition(|(_, at)| *at <= now);
        self.late_reads = waiting;
        for (w, _) in due {
            if !self.subs.is_live(w) {
                continue;
            }
            if self.fetches.contains_key(&w)
                || self.pages.contains_key(&w)
                || self.domain.outbox().awaiting(w.0)
            {
                self.read_again_later(w);
            } else if !self.domain.is_detached(w)
                && (!self.domain.needs_fetch(w) || self.domain.is_behind(w))
            {
                self.fetch(w, true);
            }
        }
    }

    /// Reads `w` again when it is known to miss messages.
    pub(super) fn read_if_behind(&mut self, w: WindowKey) {
        if self.domain.take_behind(w) {
            self.start_fetch(w);
        }
    }

    pub(in crate::session) fn start_page(&mut self, w: WindowKey, dir: PageDir) {
        let Some((ticket, edges)) = self.domain.begin_page(w, dir) else {
            return;
        };
        self.emit(edges);
        let history = Arc::clone(&self.history);
        let tx = self.page_tx.clone();
        let query = match dir {
            PageDir::Older => HistoryQuery::Before(ticket.from),
            PageDir::Newer => HistoryQuery::After(ticket.from),
        };
        // One request, no retries: a failed page leaves the edge `Failed`
        // and the view asks again.
        let task = self.aux.spawn(async move {
            let result = history.fetch(w.0, query).await;
            // A separate task may wait for room; the session never does.
            let _ = tx.send((ticket, result)).await;
        });
        if let Some((_, old)) = self.pages.insert(w, (ticket.generation, task)) {
            old.abort();
        }
    }

    pub(in crate::session) fn finish_page(
        &mut self,
        ticket: PageTicket,
        result: Result<MessagePage, crate::error::ApiError>,
    ) {
        if self
            .pages
            .get(&ticket.window)
            .is_some_and(|(generation, _)| *generation == ticket.generation)
        {
            self.pages.remove(&ticket.window);
        }
        if let Ok(page) = &result {
            self.learn_page_threads(&page.messages, ticket.threads_from);
            self.note_landed(ticket.window, None);
        }
        let out = self
            .domain
            .finish_page(ticket, result.as_ref().map_err(|_| ()));
        self.emit(out.deltas);
        // History can be read again: a refresh that failed before is due.
        let due = result.is_ok()
            && self.subs.is_live(ticket.window)
            && self.domain.is_behind(ticket.window);
        if out.revalidate || due {
            self.start_fetch(ticket.window);
        } else {
            self.read_if_behind(ticket.window);
        }
        self.start_rechecks();
        while self.aux.try_join_next().is_some() {}
    }

    pub(in crate::session) fn finish_fetch(
        &mut self,
        ticket: FetchTicket,
        result: Result<FetchReply, crate::error::ApiError>,
        online: bool,
    ) {
        let current = self
            .fetches
            .get(&ticket.window)
            .is_some_and(|(generation, _)| *generation == ticket.generation);
        if current {
            self.fetches.remove(&ticket.window);
        }
        // Offline, a page from before the subscription may lack a change that
        // no resume replays; a DM's changes all are.
        let live = online && self.subs.is_live(ticket.window) || self.domain.is_dm(ticket.window);
        // An older read may have been refused before the viewer agreed.
        if let Err(e) = result.as_ref()
            && current
        {
            self.note_consent_refusal(ticket.window.0, e);
        }
        let landed = result.is_ok();
        let retry = (result.as_ref().err()).is_none_or(crate::error::ApiError::is_retryable);
        if result.is_ok() {
            self.note_landed(ticket.window, None);
        }
        match result {
            Ok(FetchReply::Tail(fetched)) => {
                for page in &fetched.pages {
                    self.learn_page_threads(&page.messages, ticket.threads_from);
                }
                let next = self.rev.next();
                let d = self.domain.finish_fetch(
                    ticket,
                    &fetched.pages,
                    fetched.contiguous,
                    live,
                    next,
                );
                self.emit(d);
            }
            Ok(FetchReply::Around(page)) => {
                self.learn_page_threads(&page.messages, ticket.threads_from);
                let next = self.rev.next();
                let out = self.domain.finish_around(ticket, &page, live, next);
                self.emit(out.deltas);
                if out.revalidate {
                    self.start_fetch(ticket.window);
                }
            }
            Err(_) if ticket.anchor.is_some() && !online => {
                // The connection is gone: the jump stays owed and the
                // reconnect's revalidation reads around it again.
                self.domain.park_around(ticket);
            }
            Err(e) if ticket.anchor.is_some() => {
                // The jump is answered; the window reads its
                // newest page instead, so it is not left stale.
                if let Some(d) = self.domain.fail_around(ticket, e.status() == Some(404)) {
                    self.emit(d);
                    if online {
                        self.start_fetch(ticket.window);
                    }
                }
            }
            Err(_) => {
                let d = self.domain.fail_fetch(ticket, online);
                self.emit(d.into_iter().collect());
            }
        }
        if landed {
            self.read_landed(ticket.window, online);
        }
        // After a read that failed offline they wait for the connection.
        if landed || online {
            self.recheck_rows(!ticket.repeat);
        }
        if online && retry {
            self.read_behind_later(ticket.window);
        }
        // Reap finished and aborted fetch tasks so the set stays small.
        while self.aux.try_join_next().is_some() {}
    }

    /// A read of `window` brought its messages: what it still misses is read
    /// now, or after the reconnect.
    fn read_landed(&mut self, window: WindowKey, online: bool) {
        if !online {
            self.domain.connection_lost();
        } else if self.domain.take_behind(window) {
            self.start_fetch(window);
        }
    }

    /// Nothing else reads a window on screen again: without this it goes on
    /// below a gap until the next visit or connection.
    fn read_behind_later(&mut self, window: WindowKey) {
        if self.subs.is_live(window)
            && self.domain.is_behind(window)
            && !self.late_reads.iter().any(|(w, _)| *w == window)
        {
            self.read_again_after(window, BEHIND_READ_AFTER);
        }
    }
}
