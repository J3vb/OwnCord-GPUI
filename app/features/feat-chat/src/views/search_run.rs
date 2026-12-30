//! Message search (`docs/design/` UI-09): what the window searches for. The results are
//! `owncord_viewmodel::SearchResults`; the request runs through
//! `ChatActions::search` and its reply comes back through the shell.
//!
//! When a search starts and how the window opens and closes follow the
//! current client's `features/navigation/SearchOverlay.ts` (J3vb/OwnCord,
//! AGPL-3.0).

use std::time::{Duration, Instant};

use gpui::{App, Context, FocusHandle, ScrollHandle, SharedString, Task, Window};
use owncord_client::types::{
    ChannelId, MessageId, SearchFailure, SearchPage, SearchSort, SessionId,
};
use owncord_ui::streamer;
use owncord_viewmodel::{HitGroup, SearchResults, SearchStatus, SearchTicket, is_searchable};

use super::plain::say_time;
use super::rich::RelativeClock;
use super::search_hits::{HitWords, group_header};
use super::shell::ServerShell;

/// How long typing pauses before the words are searched for, and the least
/// time between two searches made that way.
const PAUSE: Duration = Duration::from_millis(300);
const SPACING: Duration = Duration::from_millis(500);

/// Where the window opens from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    /// The button in the top bar.
    Top,
    /// The box in the conversation's header.
    Header,
}

/// The open window and the search it shows.
pub(crate) struct SearchWindow {
    pub(crate) session: SessionId,
    pub(super) results: SearchResults,
    pub(super) anchor: Anchor,
    /// The conversation it was opened over, which the search can be
    /// limited to.
    pub(super) channel: Option<ChannelId>,
    /// The channel the search is limited to; `None` is the whole server.
    pub(super) scope: Option<ChannelId>,
    pub(super) sort: SearchSort,
    /// The selected hit (an index into the hits).
    pub(super) pick: usize,
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    pub(super) words: HitWords,
    pub(super) clock: RelativeClock,
    /// The request on its way; replacing it gives the old one up.
    task: Option<Task<()>>,
    /// The search that waits for typing to pause.
    wait: Option<Task<()>>,
    /// When the last search went out.
    sent: Option<Instant>,
}

impl SearchWindow {
    /// The channel of each hit; a thread's hit is of its parent.
    pub(crate) fn hit_channels(&self) -> impl Iterator<Item = ChannelId> + '_ {
        let hits = self.results.hits().iter();
        hits.map(|h| h.thread_parent_id.unwrap_or(h.channel_id))
    }
}

/// The index, among the list's children, of hit `hit`: the notice above the
/// groups takes `lead` places, each group a header and its rows.
fn child_index(groups: &[HitGroup], hit: usize, lead: usize) -> usize {
    let mut at = lead;
    for g in groups {
        at += 1;
        if hit < g.hits.end {
            return at + hit.saturating_sub(g.hits.start);
        }
        at += g.hits.len();
    }
    at
}

impl ServerShell {
    /// Whether the search window is open.
    pub fn search_open(&self) -> bool {
        self.search_window.is_some()
    }

    /// Where the open window's search is (tests).
    pub fn search_status(&self) -> Option<SearchStatus> {
        self.search_window.as_ref().map(|p| p.results.status())
    }

    /// The open window's hits in the order shown (tests).
    pub fn search_hit_ids(&self) -> Vec<MessageId> {
        self.search_window.as_ref().map_or_else(Vec::new, |p| {
            p.results.hits().iter().map(|h| h.message_id).collect()
        })
    }

    /// The server searched.
    pub(super) fn search_session(&self) -> Option<SessionId> {
        self.search_window.as_ref().map(|p| p.session)
    }

    /// The header over each group of hits and the words of its hits (tests).
    pub fn search_groups(&self, cx: &App) -> Vec<(SharedString, Vec<String>)> {
        let Some(p) = &self.search_window else {
            return Vec::new();
        };
        let time = say_time(self.models.read(cx), None, cx);
        let words = |i: usize| {
            let hit = p.results.hits().get(i)?;
            let names = self.names.borrow();
            let asked = (hit.content.as_ref(), p.results.terms());
            let shown = p.words.preview(asked, streamer::on(cx), &names, &time);
            Some(shown.text.clone())
        };
        (p.results.groups().into_iter())
            .map(|g| {
                let header = group_header(self, &g, cx).resolve();
                (header, g.hits.filter_map(words).collect())
            })
            .collect()
    }

    /// The window's field's text (tests).
    pub fn search_text(&self, cx: &App) -> SharedString {
        self.search.value(cx)
    }

    /// The window's field (tests).
    pub fn search_field(&self) -> &owncord_ui::kit::TextField {
        &self.search
    }

    /// The open window's selected hit (tests).
    pub fn search_pick(&self) -> Option<usize> {
        self.search_window.as_ref().map(|p| p.pick)
    }

    /// Opens the window with an empty field, or gives the open one's field
    /// the keyboard.
    pub(crate) fn open_search(
        &mut self,
        anchor: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_window.is_none() {
            let Some(session) = self.session(cx) else {
                return;
            };
            self.close_popout(cx);
            self.switcher.open = false;
            self.members_overlay = false;
            self.sidebar_overlay = false;
            self.status_menu = false;
            let channel = self.shown_channel(cx).filter(|_| !self.asks_age());
            self.search_window = Some(SearchWindow {
                session,
                results: SearchResults::new(),
                anchor,
                channel,
                scope: None,
                sort: SearchSort::Recent,
                pick: 0,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                words: HitWords::default(),
                clock: RelativeClock::default(),
                task: None,
                wait: None,
                sent: None,
            });
            self.search_suggest = None;
            self.search.set_value("", window, cx);
        }
        self.search.focus(window, cx);
        self.refresh_search_suggest(window, cx);
        cx.notify();
    }

    /// Ctrl+F and the box in the conversation's header: the window opens
    /// under that box where one shows.
    pub(crate) fn focus_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(self.header_anchor(cx), window, cx);
    }

    fn header_anchor(&self, cx: &App) -> Anchor {
        if self.open.is_some() && self.content(cx).is_none() {
            Anchor::Header
        } else {
            Anchor::Top
        }
    }

    /// Opens the window and searches for `words`.
    pub(crate) fn open_search_with(
        &mut self,
        words: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_search(window, cx);
        self.open_search(self.header_anchor(cx), window, cx);
        self.search.set_value(words, window, cx);
        self.search_submit(window, cx);
    }

    /// Closes the window; the keyboard goes back to the composer if the
    /// window had it.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.search_window.take() else {
            return;
        };
        let focused = open.focus.contains_focused(window, cx) || self.search.is_focused(window, cx);
        self.search_suggest = None;
        self.search.set_value("", window, cx);
        if focused {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    /// The words changed: they are searched for once typing pauses. Too few
    /// to search end the results.
    pub(crate) fn search_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_search_suggest(window, cx);
        let text = self.search.value(cx).trim().to_owned();
        let now = cx.background_executor().now();
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        p.wait = None;
        if !is_searchable(&text) {
            p.results.clear();
            p.task = None;
            p.pick = 0;
        } else if p.results.query() != Some(&text) {
            let since = p.sent.map(|at| now.saturating_duration_since(at));
            let delay = since.map_or(PAUSE, |s| PAUSE.max(SPACING.saturating_sub(s)));
            let timer = cx.background_executor().timer(delay);
            p.wait = Some(cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |shell, cx| shell.search_now(cx)).ok();
            }));
        }
        cx.notify();
    }

    /// Searches for the words in the field, unless the results are theirs.
    fn search_now(&mut self, cx: &mut Context<Self>) {
        let text = self.search.value(cx).trim().to_owned();
        let shown = self.search_window.as_ref().and_then(|p| p.results.query());
        if is_searchable(&text) && shown != Some(&text) {
            self.start_search(text, cx);
        }
    }

    /// Enter in the field: opens the selected hit when the results are for
    /// its words, otherwise searches at once.
    pub(crate) fn search_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.value(cx).trim().to_owned();
        let Some(p) = self.search_window.as_ref() else {
            return;
        };
        if p.results.query() == Some(&text) && !p.results.hits().is_empty() {
            let at = p.pick;
            self.open_hit(at, window, cx);
        } else if is_searchable(&text) {
            self.search_suggest = None;
            self.start_search(text, cx);
        }
    }

    /// Runs `query` as a new search.
    fn start_search(&mut self, query: String, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        let mut request = owncord_client::types::SearchRequest::new(query);
        request.channel = p.scope;
        request.sort = p.sort;
        let ticket = p.results.start(request);
        p.pick = 0;
        p.wait = None;
        p.sent = Some(now);
        p.scroll.scroll_to_item(0);
        self.keep_unfinished_filter();
        self.dispatch_search(ticket, cx);
        cx.notify();
    }

    /// Sends the ticket's request and gives its reply to the window.
    fn dispatch_search(&mut self, ticket: SearchTicket, cx: &mut Context<Self>) {
        let Some(session) = self.search_session() else {
            return;
        };
        let chat = std::rc::Rc::clone(&self.chat);
        let reply = chat.search(session, ticket.request.clone(), cx);
        let task = cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |shell, cx| shell.search_reply(&ticket, reply, cx))
                .ok();
        });
        if let Some(p) = self.search_window.as_mut() {
            p.task = Some(task);
        }
    }

    /// A reply came in; one to a replaced search is dropped.
    fn search_reply(
        &mut self,
        ticket: &SearchTicket,
        reply: Result<SearchPage, SearchFailure>,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        let picked = p.results.hits().get(p.pick).map(|h| h.message_id);
        if p.results.finish(ticket, reply) {
            // Older hits join the groups above, so the pick may have moved.
            let hits = p.results.hits();
            let at = picked.and_then(|id| hits.iter().position(|h| h.message_id == id));
            p.pick = at.unwrap_or(0);
            cx.notify();
        }
    }

    /// Sets the scope and searches again.
    pub(super) fn set_search_scope(&mut self, scope: Option<ChannelId>, cx: &mut Context<Self>) {
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        if p.scope != scope {
            p.scope = scope;
            self.search_again(cx);
        }
    }

    /// Sets the sort and searches again.
    pub(super) fn set_search_sort(&mut self, sort: SearchSort, cx: &mut Context<Self>) {
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        if p.sort != sort {
            p.sort = sort;
            self.search_again(cx);
        }
    }

    fn search_again(&mut self, cx: &mut Context<Self>) {
        let text = self.search.value(cx).trim().to_owned();
        if is_searchable(&text) {
            self.start_search(text, cx);
        }
        cx.notify();
    }

    pub(super) fn load_more_hits(&mut self, cx: &mut Context<Self>) {
        let ticket = self
            .search_window
            .as_mut()
            .and_then(|p| p.results.load_more());
        if let Some(t) = ticket {
            self.dispatch_search(t, cx);
            cx.notify();
        }
    }

    pub(super) fn retry_search(&mut self, cx: &mut Context<Self>) {
        let ticket = self.search_window.as_mut().and_then(|p| p.results.retry());
        if let Some(t) = ticket {
            self.dispatch_search(t, cx);
            cx.notify();
        }
    }

    /// Moves the selection by `step` hits.
    pub(crate) fn step_pick(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        let count = p.results.hits().len();
        if count == 0 {
            return;
        }
        let next = p.pick.saturating_add_signed(step).min(count - 1);
        p.pick = next;
        let lead = usize::from(p.results.too_broad());
        p.scroll
            .scroll_to_item(child_index(&p.results.groups(), next, lead));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::ChannelId;

    use super::*;

    fn group(channel: i64, hits: std::ops::Range<usize>) -> HitGroup {
        HitGroup {
            channel: ChannelId::new(channel).unwrap(),
            parent: None,
            name: format!("c{channel}"),
            hits,
        }
    }

    /// Each group is a header and its rows; a notice above shifts all.
    #[test]
    fn a_hit_sits_after_its_group_header() {
        let groups = [group(1, 0..2), group(2, 2..3)];
        assert_eq!(child_index(&groups, 0, 0), 1);
        assert_eq!(child_index(&groups, 1, 0), 2);
        assert_eq!(child_index(&groups, 2, 0), 4);
        assert_eq!(child_index(&groups, 2, 1), 5);
    }
}
