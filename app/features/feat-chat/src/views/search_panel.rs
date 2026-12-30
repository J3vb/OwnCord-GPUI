//! Message search (`docs/design/` UI-09, UI-32): the top field takes the
//! words, Enter runs the search and the results open
//! in the right panel, grouped by channel. The state is
//! `owncord_viewmodel::SearchResults`; the request runs through
//! `ChatActions::search` and its reply comes back through the shell.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    Byline, ChannelId, JumpLanding, MessageId, SEARCH_PAGE, SearchFailure, SearchHit, SearchPage,
    SearchSort, SessionId, UserId, WindowKey,
};
use owncord_services::{Spot, file_picture};
use owncord_ui::Avatar;
use owncord_ui::components::AuthorTag;
use owncord_ui::kit::{Button, ButtonKind, IconName, icon, spinner_of};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::theme::parse_hex;
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{AvatarPicture, play_on_hover};
use owncord_ui::{Key, Text, Theme, UserText, streamer};
use owncord_viewmodel::{
    FilterChip, HitGroup, SearchResults, SearchStatus, SearchTicket, filter_chips, hit_time,
    is_searchable, remove_filter,
};

use super::plain::say_time;
use super::rich::{NameIndex, RelativeClock};
use super::search_hits::{HitWords, group_header};
use super::shell::ServerShell;
use owncord_ui::time_text;

/// The results panel's width.
pub const PANEL_WIDTH: f32 = 380.;

/// A message in a thread to open, once the thread is known: a search hit or
/// a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThreadHit {
    pub(crate) session: SessionId,
    /// The channel in the main pane when it was asked for: a reader who went
    /// elsewhere meanwhile is left there.
    pub(crate) from: Option<ChannelId>,
    pub(crate) thread: ChannelId,
    pub(crate) message: MessageId,
}

/// What the top field does with what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SearchMode {
    /// Ctrl+K: JUMP TO results in a popup, until the field loses the focus.
    Jump,
    /// Enter searches messages.
    #[default]
    Messages,
}

/// The open results panel and the search it shows.
pub(crate) struct SearchPanel {
    pub(crate) session: SessionId,
    pub(super) results: SearchResults,
    /// The channel the search is limited to; `None` is the whole server.
    pub(super) scope: Option<ChannelId>,
    pub(super) sort: SearchSort,
    /// The selected hit (an index into the hits), and how often a key moved
    /// the list to it.
    pub(super) pick: usize,
    pub(super) steps: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    words: HitWords,
    clock: RelativeClock,
    /// The request on its way; replacing it gives the old one up.
    task: Option<Task<()>>,
}

impl SearchPanel {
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
    /// Whether the results panel is open.
    pub fn search_panel_open(&self) -> bool {
        self.search_panel.is_some()
    }

    /// Where the open panel's search is (tests).
    pub fn search_status(&self) -> Option<SearchStatus> {
        self.search_panel.as_ref().map(|p| p.results.status())
    }

    /// The open panel's hits in the order shown (tests).
    pub fn search_hit_ids(&self) -> Vec<MessageId> {
        self.search_panel.as_ref().map_or_else(Vec::new, |p| {
            p.results.hits().iter().map(|h| h.message_id).collect()
        })
    }

    /// The server searched.
    pub(super) fn search_session(&self) -> Option<SessionId> {
        self.search_panel.as_ref().map(|p| p.session)
    }

    /// The header over each group of hits and the words of its hits (tests).
    pub fn search_groups(&self, cx: &App) -> Vec<(SharedString, Vec<String>)> {
        let Some(p) = &self.search_panel else {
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

    /// The top field's text (tests).
    pub fn search_text(&self, cx: &App) -> SharedString {
        self.search.value(cx)
    }

    /// The top field (tests).
    pub fn search_field(&self) -> &owncord_ui::kit::TextField {
        &self.search
    }

    /// The open panel's selected hit (tests).
    pub fn search_pick(&self) -> Option<usize> {
        self.search_panel.as_ref().map(|p| p.pick)
    }

    /// The words the open panel's results are for.
    pub(crate) fn shown_query(&self) -> Option<&str> {
        self.search_panel.as_ref().and_then(|p| p.results.query())
    }

    /// Switches the top field between jumping and message search.
    pub(crate) fn set_search_mode(
        &mut self,
        mode: SearchMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_mode = mode;
        self.search_short = false;
        let key = match mode {
            SearchMode::Jump => Key::SearchJumpPlaceholder,
            SearchMode::Messages => Key::SearchMessagesPlaceholder,
        };
        self.search.set_placeholder(Text::new(key), window, cx);
    }

    /// The field is for messages again, with the words of the open results.
    pub(crate) fn rest_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_search_mode(SearchMode::Messages, window, cx);
        let words = self.shown_query().unwrap_or_default().to_owned();
        self.search.set_value(words, window, cx);
    }

    /// A click or Ctrl+F: the field takes the focus in message-search mode, showing
    /// the open search's words so they can be changed.
    pub(crate) fn focus_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_focused(window, cx) {
            self.set_search_mode(SearchMode::Messages, window, cx);
        } else {
            self.rest_search(window, cx);
        }
        self.search.focus(window, cx);
        self.refresh_search_suggest(window, cx);
        cx.notify();
    }

    /// Enter in message-search mode: opens the selected hit when the field
    /// still holds the words shown, otherwise runs the search.
    pub(crate) fn submit_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.search_panel
            && p.results.query() == Some(self.search.value(cx).trim())
            && !p.results.hits().is_empty()
        {
            let at = p.pick;
            self.open_hit(at, window, cx);
            return;
        }
        self.search_messages(window, cx);
    }

    /// Runs `query` as a new search, opening the panel.
    pub(super) fn start_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        if self
            .search_panel
            .as_ref()
            .is_some_and(|p| p.session != session)
        {
            self.search_panel = None;
        }
        // The panel takes the place of the member list and the thread,
        // overlay or docked.
        self.members_overlay = false;
        self.close_popout(cx);
        self.close_thread(cx);
        let panel = self.search_panel.get_or_insert_with(|| SearchPanel {
            session,
            results: SearchResults::new(),
            scope: None,
            sort: SearchSort::Recent,
            pick: 0,
            steps: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            words: HitWords::default(),
            clock: RelativeClock::default(),
            task: None,
        });
        let mut request = owncord_client::types::SearchRequest::new(query);
        request.channel = panel.scope;
        request.sort = panel.sort;
        let ticket = panel.results.start(request);
        panel.pick = 0;
        panel.scroll.scroll_to_item(0);
        self.dispatch_search(ticket, cx);
        cx.notify();
    }

    /// Sends the ticket's request and gives its reply to the panel.
    fn dispatch_search(&mut self, ticket: SearchTicket, cx: &mut Context<Self>) {
        let Some(session) = self.search_panel.as_ref().map(|p| p.session) else {
            return;
        };
        let chat = std::rc::Rc::clone(&self.chat);
        let reply = chat.search(session, ticket.request.clone(), cx);
        let task = cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |shell, cx| shell.search_reply(&ticket, reply, cx))
                .ok();
        });
        if let Some(p) = self.search_panel.as_mut() {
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
        let Some(p) = self.search_panel.as_mut() else {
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
    fn set_scope(&mut self, scope: Option<ChannelId>, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.as_mut() else {
            return;
        };
        if p.scope != scope {
            p.scope = scope;
            self.search_again(cx);
        }
    }

    /// Sets the sort and searches again.
    fn set_sort(&mut self, sort: SearchSort, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.as_mut() else {
            return;
        };
        if p.sort != sort {
            p.sort = sort;
            self.search_again(cx);
        }
    }

    fn search_again(&mut self, cx: &mut Context<Self>) {
        let query = self
            .search_panel
            .as_ref()
            .and_then(|p| p.results.query())
            .map(str::to_owned);
        if let Some(q) = query {
            self.start_search(q, cx);
        }
        cx.notify();
    }

    /// Takes a filter out of the query, in the field too, and searches
    /// again (or ends the search when too little is left).
    fn remove_chip(&mut self, chip: &FilterChip, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.as_mut() else {
            return;
        };
        let Some(query) = p.results.query() else {
            return;
        };
        let next = remove_filter(query, chip);
        if is_searchable(&next) {
            self.search.set_value(next.clone(), window, cx);
            self.start_search(next.trim().to_owned(), cx);
        } else {
            p.results.clear();
            p.task = None;
            p.pick = 0;
            self.search.set_value(next, window, cx);
            cx.notify();
        }
    }

    fn load_more_hits(&mut self, cx: &mut Context<Self>) {
        let ticket = self
            .search_panel
            .as_mut()
            .and_then(|p| p.results.load_more());
        if let Some(t) = ticket {
            self.dispatch_search(t, cx);
            cx.notify();
        }
    }

    fn retry_search(&mut self, cx: &mut Context<Self>) {
        let ticket = self.search_panel.as_mut().and_then(|p| p.results.retry());
        if let Some(t) = ticket {
            self.dispatch_search(t, cx);
            cx.notify();
        }
    }

    /// Closes the panel (its X); the member list comes back.
    pub(crate) fn close_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_panel.take().is_some() {
            self.rest_search(window, cx);
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    /// Another panel takes the results' place. The words leave the field
    /// too, so it does not offer them as a jump; a focus elsewhere stays.
    pub(crate) fn replace_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.take() else {
            return;
        };
        let focused = p.focus.contains_focused(window, cx) || self.search.is_focused(window, cx);
        self.rest_search(window, cx);
        if focused {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    /// Moves the selection by `step` hits.
    pub(crate) fn step_pick(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.as_mut() else {
            return;
        };
        let count = p.results.hits().len();
        if count == 0 {
            return;
        }
        let next = p.pick.saturating_add_signed(step).min(count - 1);
        p.pick = next;
        p.steps += 1;
        let lead = usize::from(p.results.too_broad());
        p.scroll
            .scroll_to_item(child_index(&p.results.groups(), next, lead));
        cx.notify();
    }

    /// Whether the panel has hits to pick from.
    pub(crate) fn search_has_hits(&self) -> bool {
        self.search_panel
            .as_ref()
            .is_some_and(|p| !p.results.hits().is_empty())
    }

    /// Opens hit `index` (Enter or a click): the channel opens and the
    /// list jumps to the message. A hit in a thread opens the thread beside
    /// its parent channel, in the results' place.
    pub(crate) fn open_hit(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.search_panel.as_mut() else {
            return;
        };
        let Some(hit) = p.results.hits().get(index).cloned() else {
            return;
        };
        p.pick = index;
        let session = p.session;
        // A newer pick wins over one whose thread is still being read.
        self.pending_hit = None;
        let channel = hit.thread_parent_id.unwrap_or(hit.channel_id);
        let m = self.models.read(cx);
        // Deleted or hidden since the search ran.
        if m.shown_tree().read(cx).session() == Some(session)
            && m.shown_tree().read(cx).channel(channel).is_none()
            && !m.direct.read(cx).is_dm(session, channel)
        {
            Toast::new(ToastKind::Info, Text::new(Key::JumpChannelGone)).show(cx);
            cx.notify();
            return;
        }
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_channel(session, channel) {
                cx.notify();
            }
        });
        if hit.thread_parent_id.is_none() {
            self.chat
                .jump_to_message(session, WindowKey(channel), hit.message_id, cx);
        } else {
            self.open_thread_hit(
                ThreadHit {
                    session,
                    from: Some(channel),
                    thread: hit.channel_id,
                    message: hit.message_id,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Opens the thread of `hit` at its message; a thread that is not known
    /// (an old, archived one) is read first.
    pub(crate) fn open_thread_hit(&mut self, hit: ThreadHit, cx: &mut Context<Self>) {
        self.pending_hit = Some(hit);
        self.open_pending_hit(cx);
        if self.pending_hit.is_none() {
            return;
        }
        let answer = self.chat.load_thread(hit.session, hit.thread, cx);
        cx.spawn(async move |this, cx| {
            let landing = answer.await;
            let done = this.update(cx, |s, cx| {
                if s.pending_hit != Some(hit) {
                    return;
                }
                if landing != JumpLanding::Found {
                    s.pending_hit = None;
                    jump_notice(landing, cx);
                }
            });
            drop(done);
        })
        .detach();
    }

    /// Opens the thread hit waited for, if its thread has arrived; drops the
    /// wait when its channel is no longer shown.
    pub(crate) fn open_pending_hit(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.pending_hit else {
            return;
        };
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        if (nav.session(), nav.main_channel()) != (Some(hit.session), hit.from) {
            self.pending_hit = None;
            return;
        }
        if m.threads.read(cx).get(hit.session, hit.thread).is_some() {
            self.pending_hit = None;
            self.jump_to(hit.thread, hit.message, cx);
        }
    }

    /// Up, Down, Enter and Escape while the panel has the focus.
    fn panel_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        match k.key.as_str() {
            "down" => self.step_pick(1, cx),
            "up" => self.step_pick(-1, cx),
            "enter" => {
                // On one of the panel's buttons Enter is for the button.
                let Some(p) = (self.search_panel.as_ref()).filter(|p| p.focus.is_focused(window))
                else {
                    return;
                };
                self.open_hit(p.pick, window, cx);
            }
            "escape" => self.close_search_panel(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn segmented(
    segments: Vec<(&'static str, SharedString, bool, AnyListener)>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex()
        .flex_none()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_control)
        .overflow_hidden()
        .children(segments.into_iter().map(|(name, label, active, on_click)| {
            owncord_ui::pressable(div().id(name), cx)
                .debug_selector(move || name.into())
                .px(t.space.s3)
                .py(t.space.s1)
                .max_w(px(160.))
                .truncate()
                .text_size(t.text.sm)
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(c.bg_active)
                        .text_color(c.header_primary)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!active, |d| {
                    d.text_color(c.text_muted).hover(move |s| s.bg(c.bg_hover))
                })
                .on_click(on_click)
                .child(UserText::new(label).0)
        }))
        .into_any_element()
}

type AnyListener = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

fn listener(f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyListener {
    Box::new(f)
}

/// A centred state: a glyph, a line, an optional hint and button.
fn state_block(
    selector: &'static str,
    glyph: IconName,
    tint: Hsla,
    title: Text,
    hint: Option<Text>,
    button: Option<AnyElement>,
    t: &owncord_ui::theme::ThemeTokens,
) -> AnyElement {
    let c = t.colors;
    div()
        .debug_selector(move || selector.into())
        .flex()
        .flex_col()
        .items_center()
        .gap(t.space.s2)
        .px(t.space.s4)
        .py(t.space.s8)
        .text_center()
        .child(icon(glyph).size(px(24.)).text_color(tint))
        .child(
            div()
                .text_size(t.text.md)
                .text_color(c.text_normal)
                .child(title.resolve()),
        )
        .children(hint.map(|h| {
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(h.resolve())
        }))
        .children(button)
        .into_any_element()
}

/// What a row shows of a hit's author: the name and the role colour.
struct Author {
    name: SharedString,
    color: Option<Hsla>,
}

/// The members among the authors of `hits`, by their names of now.
fn authors(shell: &ServerShell, hits: &[SearchHit], cx: &App) -> HashMap<UserId, Author> {
    let members = shell.models.read(cx).shown_members().read(cx);
    let wrote: HashSet<UserId> = hits.iter().map(|h| h.user.id).collect();
    let mut map = HashMap::new();
    for g in members.groups() {
        for e in &g.entries {
            if let Some(m) = members.members().get(e.index)
                && wrote.contains(&m.user)
            {
                map.insert(
                    m.user,
                    Author {
                        name: SharedString::from(m.name.to_string()),
                        color: e.color.as_deref().and_then(parse_hex),
                    },
                );
            }
        }
    }
    map
}

fn author_of(hit: &SearchHit, known: &HashMap<UserId, Author>) -> (SharedString, Option<Hsla>) {
    if let Some(w) = &hit.webhook_author {
        return (SharedString::from(w.name.clone()), None);
    }
    if let Some(i) = &hit.imported_author {
        return (SharedString::from(i.name.clone()), None);
    }
    match known.get(&hit.user.id) {
        Some(a) => (a.name.clone(), a.color),
        None => (SharedString::from(hit.user.username.clone()), None),
    }
}

/// The picture of a hit's author, by the same choice as [`author_of`].
fn hit_picture(hit: &SearchHit, session: SessionId, names: &NameIndex) -> Option<AvatarPicture> {
    let spot = Spot("search-hit", hit.message_id.get());
    if let Some(w) = &hit.webhook_author {
        return file_picture(session, w.avatar_id.as_ref()?, spot);
    }
    if hit.imported_author.is_some() {
        return None;
    }
    let avatar = hit.user.avatar.as_deref();
    names.byline_picture(Some(hit.user.id), &Byline::Member, avatar, spot)
}

/// Says why a jump to a message did not land.
pub(crate) fn jump_notice(landing: JumpLanding, cx: &mut App) {
    let (kind, why) = match landing {
        JumpLanding::Found => return,
        JumpLanding::Gone => (ToastKind::Info, Key::JumpGone),
        JumpLanding::Failed => (ToastKind::Error, Key::JumpFailed),
    };
    Toast::new(kind, Text::new(why)).show(cx);
}

/// What a hit says. The server sends no files with one, so `attachment`
/// stands for a message that has only those.
fn words_of<'a>(hit: &'a SearchHit, attachment: &'a str) -> &'a str {
    match &hit.sticker {
        _ if !hit.content.is_empty() => &hit.content,
        Some(sticker) => &sticker.name,
        None => attachment,
    }
}

/// The label of a hit whose author is no member, by the same choice as
/// [`author_of`].
fn tag_of(hit: &SearchHit, index: usize) -> Option<AuthorTag> {
    let id = ("search-hit-tag", index);
    if hit.webhook_author.is_some() {
        Some(AuthorTag::webhook(id))
    } else {
        hit.imported_author
            .is_some()
            .then(|| AuthorTag::imported(id))
    }
}

/// The results panel (UI-32).
pub(crate) fn search_panel(shell: &ServerShell, cx: &mut Context<ServerShell>) -> AnyElement {
    let Some(panel) = shell.search_panel.as_ref() else {
        return div().into_any_element();
    };
    let t = *Theme::of(cx);
    let c = t.colors;
    let status = panel.results.status();
    let hits = panel.results.hits();

    // Scope: the channel searched, or the one open now.
    let open = shell.shown_channel(cx).filter(|_| !shell.asks_age());
    let scoped = panel.scope;
    let scope_target = scoped.or(open);
    let channel_name = scope_target
        .and_then(|id| {
            shell
                .models
                .read(cx)
                .shown_tree()
                .read(cx)
                .channel(id)
                .cloned()
        })
        .map(|ch| ch.name.to_string());
    // DMs are not in the channel tree, and take no "#".
    let scope_label = match channel_name {
        Some(name) => Text::new(Key::SearchScopeChannel).arg("channel", name),
        None => {
            let title = shell.open.as_ref().zip(scope_target).and_then(|(o, id)| {
                super::dm_data::dm_title(shell.models.read(cx), o.session, id, cx)
            });
            Text::new(Key::SearchScopeDm).arg("name", title.unwrap_or_default().to_string())
        }
    };
    let mut scopes = vec![(
        "search-scope-server",
        Text::new(Key::SearchScopeServer).resolve(),
        scoped.is_none(),
        listener(cx.listener(|this, _, _, cx| this.set_scope(None, cx))),
    )];
    // Without an open channel (UI-112) there is only the server to search.
    if scope_target.is_some() {
        scopes.push((
            "search-scope-channel",
            scope_label.resolve(),
            scoped.is_some(),
            listener(cx.listener(move |this, _, _, cx| this.set_scope(scope_target, cx))),
        ));
    }
    let scope = segmented(scopes, cx);
    let sort = segmented(
        vec![
            (
                "search-sort-newest",
                Text::new(Key::SearchSortNewest).resolve(),
                panel.sort == SearchSort::Recent,
                listener(cx.listener(|this, _, _, cx| this.set_sort(SearchSort::Recent, cx))),
            ),
            (
                "search-sort-best",
                Text::new(Key::SearchSortBest).resolve(),
                panel.sort == SearchSort::Relevance,
                listener(cx.listener(|this, _, _, cx| this.set_sort(SearchSort::Relevance, cx))),
            ),
        ],
        cx,
    );

    let chips: Vec<AnyElement> = panel
        .results
        .query()
        .map(filter_chips)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, chip)| {
            let label = format!("{}: {}", chip.key, chip.value);
            div()
                .id(("search-chip", i))
                .debug_selector(move || format!("search-chip-{i}"))
                .flex()
                .items_center()
                .gap(t.space.s1)
                .pl(t.space.s2)
                .pr(t.space.s1)
                .py(px(2.))
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border_control)
                .bg(c.bg_input)
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(UserText::new(label).0)
                .child(
                    owncord_ui::pressable(div().id(("search-chip-remove", i)), cx)
                        .debug_selector(move || format!("search-chip-remove-{i}"))
                        .cursor_pointer()
                        .rounded(t.radius.sm)
                        .hover(move |s| s.bg(c.bg_hover))
                        .tooltip(owncord_ui::kit::tooltip(
                            Text::new(Key::SearchRemoveFilter).resolve(),
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remove_chip(&chip, window, cx)
                        }))
                        .child(icon(IconName::X).size(px(12.)).text_color(c.text_muted)),
                )
                .into_any_element()
        })
        .collect();

    let count_line = (!hits.is_empty()).then(|| {
        let n = hits.len();
        let text = if n == 1 && !panel.results.has_more() {
            Text::new(Key::SearchCountOne)
        } else if panel.results.has_more() {
            Text::new(Key::SearchCountMore).arg("count", n.to_string())
        } else {
            Text::new(Key::SearchCount).arg("count", n.to_string())
        };
        div()
            .debug_selector(|| "search-count".into())
            .px(t.space.s3)
            .pt(t.space.s2)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(text.resolve())
    });

    let body = match status {
        SearchStatus::Idle => Vec::new(),
        SearchStatus::Loading => {
            let spinner = div()
                .debug_selector(|| "search-spinner".into())
                .flex()
                .justify_center()
                .pb(t.space.s1)
                .text_color(c.text_muted)
                .child(spinner_of(px(24.)))
                .into_any_element();
            std::iter::once(spinner)
                .chain((0..3).map(|i| {
                    div()
                        .debug_selector(move || format!("search-skeleton-{i}"))
                        .h(px(64.))
                        .rounded(t.radius.md)
                        .bg(c.bg_input)
                        .into_any_element()
                }))
                .collect()
        }
        SearchStatus::Failed(f) => vec![failed_state(f, cx, &t)],
        SearchStatus::Ready | SearchStatus::LoadingMore | SearchStatus::MoreFailed(_) => {
            if hits.is_empty() {
                vec![state_block(
                    "search-none",
                    IconName::CircleX,
                    c.text_muted,
                    Text::new(Key::SearchNone),
                    Some(Text::new(Key::SearchNoneHint)),
                    None,
                    &t,
                )]
            } else {
                hit_list(shell, panel, status, cx, &t)
            }
        }
    };

    let focus = panel.focus.clone();
    div()
        .id("search-panel")
        .debug_selector(|| "search-panel".into())
        .track_focus(&focus)
        .on_key_down(cx.listener(ServerShell::panel_key))
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .rounded(t.radius.panel)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .overflow_hidden()
        .child(
            div()
                .h(t.layout.header_height)
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .border_b_1()
                .border_color(c.border)
                .child(
                    icon(IconName::Search)
                        .size(px(16.))
                        .text_color(c.text_muted),
                )
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::BOLD)
                        .text_size(t.text.lg)
                        .text_color(c.header_primary)
                        .child(Text::new(Key::SearchResultsTitle).resolve()),
                )
                .child(
                    owncord_ui::pressable(div().id("search-close"), cx)
                        .debug_selector(|| "search-close".into())
                        .cursor_pointer()
                        .p(t.space.s1)
                        .rounded(t.radius.sm)
                        .hover(move |s| s.bg(c.bg_hover))
                        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Close).resolve()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_search_panel(window, cx);
                        }))
                        .child(icon(IconName::X).size(px(16.)).text_color(c.text_muted)),
                ),
        )
        .child(
            div()
                .flex_none()
                .px(t.space.s3)
                .pt(t.space.s3)
                .flex()
                .flex_wrap()
                .justify_between()
                .gap(t.space.s2)
                .child(scope)
                .child(sort),
        )
        .when(!chips.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .px(t.space.s3)
                    .pt(t.space.s2)
                    .flex()
                    .flex_wrap()
                    .gap(t.space.s2)
                    .children(chips),
            )
        })
        .children(count_line)
        .child(
            div()
                .id("search-body")
                .debug_selector(|| "search-body".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(t.space.s3)
                .flex()
                .flex_col()
                .gap(t.space.s2)
                .children(body)
                .with_bar_of(&panel.scroll, Bar::List),
        )
        .into_any_element()
}

/// The first page failed: how the failure reads (32S).
fn failed_state(
    failure: SearchFailure,
    cx: &mut Context<ServerShell>,
    t: &owncord_ui::theme::ThemeTokens,
) -> AnyElement {
    let c = t.colors;
    match failure {
        SearchFailure::RateLimited => state_block(
            "search-rate-limited",
            IconName::Timer,
            c.text_warning,
            Text::new(Key::SearchRateLimited),
            None,
            None,
            t,
        ),
        SearchFailure::BadQuery => state_block(
            "search-bad-filter",
            IconName::TriangleAlert,
            c.text_warning,
            Text::new(Key::SearchBadFilter),
            None,
            None,
            t,
        ),
        SearchFailure::Network | SearchFailure::NotAllowed | SearchFailure::Other => {
            let retry = cx.listener(|this, (): &(), _, cx| this.retry_search(cx));
            state_block(
                "search-failed",
                IconName::CircleAlert,
                c.text_danger,
                Text::new(Key::SearchFailed),
                None,
                Some(retry_button("search-retry", retry)),
                t,
            )
        }
    }
}

fn retry_button(
    selector: &'static str,
    on_click: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .debug_selector(move || selector.into())
        .child(
            Button::new(selector, ButtonKind::Secondary, Text::new(Key::SearchRetry))
                .on_click(move |window, cx| on_click(&(), window, cx)),
        )
        .into_any_element()
}

/// "In thread" with the name of the thread a hit is in.
fn in_thread(name: &str, cx: &App) -> SharedString {
    let name = streamer::line(name, cx).0;
    Text::new(Key::SearchInThread).arg("name", name).resolve()
}

/// The grouped hits and what sits under them.
fn hit_list(
    shell: &ServerShell,
    panel: &SearchPanel,
    status: SearchStatus,
    cx: &mut Context<ServerShell>,
    t: &owncord_ui::theme::ThemeTokens,
) -> Vec<AnyElement> {
    let c = t.colors;
    let known = authors(shell, panel.results.hits(), cx);
    let tz = shell.models.read(cx).tz().clone();
    let blocks = shell.models.read(cx).blocks.read(cx).clone();
    let hits = panel.results.hits();
    let terms = panel.results.terms();
    let names = shell.names.borrow();
    let attachment = Text::new(Key::ReplyAttachment).resolve();
    let mut out: Vec<AnyElement> = Vec::new();

    if panel.results.too_broad() {
        out.push(state_block(
            "search-too-broad",
            IconName::Funnel,
            c.text_warning,
            Text::new(Key::SearchTooBroad).arg("count", SEARCH_PAGE.to_string()),
            None,
            None,
            t,
        ));
    }

    for (gi, group) in panel.results.groups().into_iter().enumerate() {
        out.push(
            div()
                .debug_selector(move || format!("search-group-{gi}"))
                .px(t.space.s2)
                .pt(t.space.s2)
                .truncate()
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_faint)
                .child(group_header(shell, &group, cx).resolve())
                .into_any_element(),
        );
        for i in group.hits.clone() {
            let Some(hit) = hits.get(i) else {
                continue;
            };
            let (name, color) = author_of(hit, &known);
            let color = Theme::name_color(color, cx);
            let picture = hit_picture(hit, panel.session, &names);
            let when = hit_time(hit, &tz).map(|l| {
                time_text(
                    shell
                        .models
                        .read(cx)
                        .times
                        .read(cx)
                        .time_label(l, shell.today),
                )
            });
            let hidden = blocks.is_blocked(panel.session, hit.user.id);
            let blocked = hidden.then(|| Text::new(Key::BlockedMessage).resolve());
            let content = if let Some(words) = &blocked {
                words.as_ref()
            } else {
                words_of(hit, &attachment)
            };
            // No mark in the stand-in: its words are not the hit's.
            let terms = if hidden { &[] } else { terms };
            let on = Some((&panel.clock, shell.search_pane.entity_id()));
            let time = say_time(shell.models.read(cx), on, cx);
            let streaming = owncord_ui::streamer::on(cx);
            let preview = (panel.words).preview((content, terms), streaming, &names, &time);
            let mark = HighlightStyle {
                background_color: Some(c.yellow.opacity(0.28)),
                ..HighlightStyle::default()
            };
            let text = StyledText::new(SharedString::from(preview.text.clone()))
                .with_highlights(preview.hits.iter().map(|r| (r.clone(), mark)));
            let selected = i == panel.pick;
            out.push(
                play_on_hover(div().id(("search-hit", i)), &picture)
                    .debug_selector(move || format!("search-hit-{i}"))
                    .relative()
                    .flex()
                    .gap(t.space.s2)
                    .p(t.space.s2)
                    .rounded(t.radius.md)
                    .border_1()
                    .border_color(c.border)
                    .bg(if selected { c.bg_active } else { c.bg_primary })
                    .cursor_pointer()
                    .when(!selected, |d| d.hover(move |s| s.bg(c.bg_hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_hit(i, window, cx);
                    }))
                    .when(selected, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "search-hit-selected".into())
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(2.))
                                .bg(c.accent),
                        )
                    })
                    .child(Avatar::new(name.clone(), px(28.)).picture(picture))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(t.space.s2)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(t.text.sm)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(color.unwrap_or(c.header_primary))
                                            .child(UserText::new(name).0),
                                    )
                                    .children(tag_of(hit, i).map(|tag| {
                                        div()
                                            .debug_selector(move || format!("search-hit-tag-{i}"))
                                            .flex_none()
                                            .child(tag)
                                    }))
                                    .children(when.map(|w| {
                                        div()
                                            .flex_none()
                                            .text_size(t.text.xs)
                                            .text_color(c.text_muted)
                                            .child(w)
                                    })),
                            )
                            .when(hit.thread_parent_id.is_some(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(t.space.s1)
                                        .text_size(t.text.xs)
                                        .text_color(c.text_muted)
                                        .child(
                                            icon(IconName::MessageSquare)
                                                .size(px(11.))
                                                .text_color(c.text_muted),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(in_thread(&hit.channel_name, cx)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .when(hidden, |d| {
                                        d.debug_selector(move || format!("search-hit-blocked-{i}"))
                                    })
                                    .line_clamp(3)
                                    .text_size(t.text.sm)
                                    .text_color(if hidden { c.text_muted } else { c.text_normal })
                                    .child(text),
                            ),
                    )
                    .into_any_element(),
            );
        }
    }

    match status {
        SearchStatus::MoreFailed(_) => {
            let retry = cx.listener(|this, (): &(), _, cx| this.retry_search(cx));
            out.push(
                div()
                    .debug_selector(|| "search-more-failed".into())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.space.s2)
                    .px(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::SearchMoreFailed).resolve())
                    .child(retry_button("search-more-retry", retry))
                    .into_any_element(),
            );
        }
        SearchStatus::LoadingMore | SearchStatus::Ready if panel.results.has_more() => {
            let more = cx.listener(|this, (): &(), _, cx| this.load_more_hits(cx));
            out.push(
                div()
                    .debug_selector(|| "search-load-more".into())
                    .pt(t.space.s2)
                    .child(
                        Button::new(
                            "search-load-more",
                            ButtonKind::Secondary,
                            Text::new(Key::SearchLoadMore),
                        )
                        .full_width()
                        .loading(status == SearchStatus::LoadingMore)
                        .on_click(move |window, cx| more(&(), window, cx)),
                    )
                    .into_any_element(),
            );
        }
        _ => {}
    }
    out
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

    #[test]
    fn a_hit_with_only_a_file_says_so() {
        let hit = |text| owncord_viewmodel::fixtures::search_hit(1, 1, "general", 1, text);
        assert_eq!(words_of(&hit(""), "Attachment"), "Attachment");
        assert_eq!(words_of(&hit("hi"), "Attachment"), "hi");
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
