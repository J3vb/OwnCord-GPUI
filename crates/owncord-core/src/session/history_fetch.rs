//! The visible panes, history reads and the DM routes.

use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::{ChannelFocus, MarkRead, MessagePage, ThreadFocus};
use owncord_proto::{ChannelId, UserId};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use super::{
    BEHIND_READ_AFTER, DmDone, DmOpened, FETCH_RETRY_DELAYS, FetchReply, Fetched, GroupDmOp,
    GroupDone, LATE_READ_AFTER, Live, MAX_GAP_PAGES, Task, new_request_id, write,
};
use crate::delta::WindowKey;
use crate::history::{HistoryQuery, HistorySource, PAGE_LIMIT};
use crate::read_state::ReadPanes;
use crate::state::{FetchTicket, PageDir, PageTicket};
use crate::subscriptions::{SubAction, VisiblePanes};

pub(super) async fn fetch_window(
    history: &dyn HistorySource,
    channel: ChannelId,
    newest: Option<owncord_proto::MessageId>,
    recheck: Option<(owncord_proto::MessageId, usize)>,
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
        // leaves a hole, and a failed older page keeps what was read. Rows
        // further down than the limit are given up: the newest page alone.
        let (mut before, mut more) = (oldest, has_more);
        let mut left = held_pages + MAX_GAP_PAGES;
        while before > floor && more {
            if left == 0 {
                pages.truncate(1);
                break;
            }
            left -= 1;
            let Ok(page) = history.fetch(channel, HistoryQuery::Before(before)).await else {
                break;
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
    // ----- subscriptions and history ---------------------------------------

    /// A `changed` result of the panes watch.
    pub(super) fn on_panes(
        &mut self,
        changed: Result<(), watch::error::RecvError>,
        live: Option<&Live>,
    ) {
        if changed.is_err() {
            self.panes_open = false;
            return;
        }
        let p = *self.panes.borrow_and_update();
        self.apply_panes(p, live);
    }

    pub(super) fn apply_panes(&mut self, panes: VisiblePanes, live: Option<&Live>) {
        self.shown_panes = panes;
        if panes.session_id.is_some_and(|s| s != self.id) {
            // Another server is on screen: this one keeps its subscriptions
            // but nothing of it is being read, and it holds no messages
            // (section 4.9).
            self.domain.close_windows();
            self.domain.leave_reading();
            self.read_nothing();
            return;
        }
        if panes.session_id == Some(self.id) && panes.main_channel.is_some() {
            self.last_main = panes.main_channel;
        }
        let panes = self.agreed_panes(panes);
        for a in self.subs.update(panes, live.is_some()) {
            self.sub_action(a, live);
        }
        let read = ReadPanes {
            reading: [
                panes.main_channel.filter(|_| panes.main_at_bottom),
                panes.open_dm.filter(|_| panes.dm_at_bottom),
                panes.thread.filter(|_| panes.thread_at_bottom),
            ]
            .map(|c| c.filter(|_| panes.window_focused)),
            live: [panes.main_channel, panes.thread, panes.open_dm],
        };
        let d = self.domain.set_read_panes(read);
        self.emit(d);
        if let Some(l) = live {
            self.send_marks(l);
        }
    }

    /// Another server is on screen: nothing is being read, and what is still
    /// subscribed to counts its own messages.
    pub(super) fn read_nothing(&mut self) {
        let p = self.subs.panes();
        let read = ReadPanes {
            reading: [None, None, None],
            live: [p.main_channel, p.thread, p.open_dm],
        };
        let d = self.domain.set_read_panes(read);
        self.emit(d);
    }

    /// Sends the `mark_read`s that are due.
    pub(super) fn send_marks(&mut self, live: &Live) {
        if self.marks_held {
            return;
        }
        for (channel_id, id) in self.domain.take_marks(Instant::now()) {
            let sent = write(
                live,
                Some(new_request_id()),
                &MarkRead {
                    channel_id,
                    message_id: Some(id),
                },
            );
            if !sent {
                self.domain.requeue_mark(channel_id, id);
            }
        }
    }

    pub(super) fn sub_action(&mut self, a: SubAction, live: Option<&Live>) {
        match a {
            SubAction::FocusChannel(c) => {
                if let Some(l) = live {
                    let _ = write(
                        l,
                        Some(new_request_id()),
                        &ChannelFocus {
                            channel_id: c,
                            read: false,
                        },
                    );
                    self.read_again_later(WindowKey(c));
                }
            }
            SubAction::FocusThread(t) => {
                self.thread_focus_at = None;
                if let Some(l) = live {
                    let id = new_request_id();
                    self.thread_focus_sent = Some(id);
                    let _ = write(l, Some(id), &ThreadFocus { thread_id: t });
                    if let Some(t) = t {
                        self.read_again_later(WindowKey(t));
                        if self.domain.lacks_post_data(t) {
                            self.read_thread(t, None);
                        }
                    }
                }
            }
            SubAction::MarkStale(w) => {
                let p = self.subs.panes();
                let visible: Vec<WindowKey> = [p.main_channel, p.thread, p.open_dm]
                    .into_iter()
                    .flatten()
                    .map(WindowKey)
                    .collect();
                let d = self.domain.mark_stale(w, &visible);
                self.emit(d);
            }
            SubAction::Revalidate { window, dm } => {
                self.domain.open_window(window, dm);
                // Paint from cache with a stale marker, then revalidate.
                let snap = self.domain.snapshot_with_edges(window, self.rev.next());
                self.emit(snap);
                if live.is_some() {
                    self.start_fetch(window);
                }
            }
        }
    }

    /// Reads the DM list again when a delete left a row without its last
    /// line, one read at a time.
    pub(super) fn reread_dms(&mut self) {
        if self.rereading_dms || !self.domain.take_dm_list_stale() {
            return;
        }
        self.rereading_dms = true;
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            let _ = tx.send(DmDone::Reread(list, closes)).await;
        });
    }

    pub(super) fn start_open_dm(
        &mut self,
        user: UserId,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let channel = match dms.open(user).await {
                Ok(r) => r.channel_id,
                Err(e) => {
                    let _ = reply.send(Err(e));
                    return;
                }
            };
            // The list is read after the open, so it holds the DM. The open
            // sends the caller no frame (G-400), so a read that still fails
            // after the retries answers with its error: the DM would
            // otherwise stay missing until the next `ready`.
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(DmDone::Opened(DmOpened {
                    channel,
                    list,
                    closes,
                    reply,
                }))
                .await;
        });
    }

    pub(super) fn start_group_dm(
        &mut self,
        op: GroupDmOp,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let marks = self.domain.dm_marks();
        self.aux.spawn(async move {
            let done = match op {
                GroupDmOp::Create { recipients, name } => dms
                    .create_group(recipients, name)
                    .await
                    .map(|s| (s.channel_id, Some(s))),
                GroupDmOp::Rename { channel, name } => {
                    dms.rename_group(channel, name).await.map(|s| (channel, s))
                }
                GroupDmOp::AddMembers { channel, users } => {
                    dms.add_members(channel, users).await.map(|s| (channel, s))
                }
                GroupDmOp::RemoveMember { channel, user } => dms
                    .remove_member(channel, user)
                    .await
                    .map(|()| (channel, None)),
                GroupDmOp::TransferOwner { channel, user } => dms
                    .transfer_owner(channel, user)
                    .await
                    .map(|s| (channel, s)),
                GroupDmOp::RemoveIcon { channel } => {
                    dms.remove_icon(channel).await.map(|s| (channel, s))
                }
            };
            match done {
                Ok((channel, summary)) => {
                    // A separate task may wait for room; the session never does.
                    let _ = tx
                        .send(DmDone::Group(Box::new(GroupDone {
                            channel,
                            marks,
                            summary,
                            reply,
                        })))
                        .await;
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            }
        });
    }

    pub(super) fn finish_dm(&mut self, done: DmDone) {
        match done {
            DmDone::Opened(opened) => self.finish_open_dm(opened),
            DmDone::Reread(list, closes) => {
                self.rereading_dms = false;
                match list {
                    Ok(list) => {
                        let d = self.domain.apply_dm_list(&list.dm_channels, closes);
                        self.emit(d);
                    }
                    Err(e) => tracing::debug!(error = %e, "the DM list was not read again"),
                }
                self.reread_dms();
            }
            DmDone::RequestRead(r) => self.finish_request_read(*r),
            DmDone::RequestDecided(r) => self.finish_request_decided(*r),
            DmDone::BlocksRead(r) => self.finish_block_read(*r),
            DmDone::BlockWritten(w) => self.finish_block_written(*w),
            DmDone::ConsentWritten(w) => self.finish_age_consent(*w),
            DmDone::Group(g) => {
                if let Some(summary) = &g.summary {
                    let d = self.domain.apply_dm_reply(summary, g.marks);
                    self.emit(d);
                }
                let _ = g.reply.send(Ok(g.channel));
            }
        }
    }

    pub(super) fn finish_open_dm(&mut self, opened: DmOpened) {
        match opened.list {
            Ok(list) => {
                let d = self.domain.apply_dm_list(&list.dm_channels, opened.closes);
                self.emit(d);
                let _ = opened.reply.send(Ok(opened.channel));
            }
            Err(e) => {
                let _ = opened.reply.send(Err(e));
            }
        }
    }

    pub(super) fn start_fetch(&mut self, w: WindowKey) {
        self.fetch(w, false);
    }

    pub(super) fn fetch(&mut self, w: WindowKey, repeat: bool) {
        let edges = self.domain.history_edges(w);
        let Some(mut ticket) = self.domain.begin_fetch(w) else {
            return;
        };
        ticket.repeat = repeat;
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
                    None => fetch_window(history.as_ref(), w.0, gap_from, recheck)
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

    pub(super) fn read_again_later(&mut self, w: WindowKey) {
        self.read_again_after(w, LATE_READ_AFTER);
    }

    fn read_again_after(&mut self, w: WindowKey, wait: Duration) {
        self.late_reads.retain(|(k, _)| *k != w);
        self.late_reads.push((w, Instant::now() + wait));
    }

    /// The second reads that are due, for windows still on screen whose first
    /// read landed, and the next try for one that shows rows and could not be
    /// brought up to date, also when they only came live. A read, page or send in flight is left to finish first:
    /// history could name a send before its answer does.
    pub(super) fn read_late(&mut self) {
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

    pub(super) fn start_page(&mut self, w: WindowKey, dir: PageDir) {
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

    pub(super) fn finish_page(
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

    pub(super) fn finish_fetch(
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
        let live = self.subs.is_live(ticket.window) || self.domain.is_dm(ticket.window);
        // An older read may have been refused before the viewer agreed.
        if let Err(e) = result.as_ref()
            && current
        {
            self.note_consent_refusal(ticket.window.0, e);
        }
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
                self.start_rechecks();
                if online {
                    self.read_if_behind(ticket.window);
                } else {
                    self.domain.connection_lost();
                }
            }
            Ok(FetchReply::Around(page)) => {
                self.learn_page_threads(&page.messages, ticket.threads_from);
                let next = self.rev.next();
                let out = self.domain.finish_around(ticket, &page, live, next);
                self.emit(out.deltas);
                if out.revalidate {
                    self.start_fetch(ticket.window);
                }
                self.start_rechecks();
                if online {
                    self.read_if_behind(ticket.window);
                } else {
                    self.domain.connection_lost();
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
        // Nothing else reads a window on screen again: without this it goes
        // on below a gap until the next visit or connection.
        if online
            && retry
            && self.subs.is_live(ticket.window)
            && self.domain.is_behind(ticket.window)
            && !self.late_reads.iter().any(|(w, _)| *w == ticket.window)
        {
            self.read_again_after(ticket.window, BEHIND_READ_AFTER);
        }
        // Reap finished and aborted fetch tasks so the set stays small.
        while self.aux.try_join_next().is_some() {}
    }
}
