//! The top bar's search field (`docs/design.md` UI-09): Ctrl+K focuses it,
//! the JUMP TO list under it holds the open server's channels, the user's
//! DMs there and the other servers, all of them until the user types; typing
//! also finds people. Up and Down pick, Enter opens (a voice channel is
//! joined), Escape leaves. Under the list a row searches the messages for
//! what is typed (`search_start`). Ctrl+F focuses the field for message
//! search instead (`search_panel`).
//!
//! What the list holds and marks follows the current client's
//! `features/navigation/QuickSwitcher.ts` (J3vb/OwnCord, AGPL-3.0).

use owncord_ui::dialog::popup;
use owncord_ui::scroll_bar::{Bar, barred_list};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnchoredPositionMode, AnyElement, App, Context, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, anchored, deferred, div,
    point, prelude::FluentBuilder as _, px, uniform_list,
};
use owncord_client::types::{ChannelId, ChannelKind, SessionId, UserId};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, Text, Theme, UserText, streamer};
use owncord_viewmodel::{DmEntry, ViewModels};

use super::autocomplete::kind_label;
use super::dm_bar::count_pill;
use super::dm_data::Pill;
use super::search_panel::SearchMode;
use super::search_start::message_search;
use super::shell::ServerShell;

/// A result's height, and how many show before the list scrolls.
pub(super) const ROW_H: f32 = 32.;
const ROWS_SHOWN: usize = 10;

/// Where a result leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpTarget {
    /// A channel of the open server; a voice channel is joined.
    Channel(SessionId, ChannelId, ChannelKind),
    /// One of the user's DMs on the open server; `true` for a group.
    Dm(SessionId, ChannelId, bool),
    /// Someone on the open server the user has no DM with yet.
    Person(SessionId, UserId),
    /// A server with a live session.
    Server(SessionId),
}

impl JumpTarget {
    fn glyph(self) -> IconName {
        match self {
            Self::Channel(_, _, kind) => kind_label(kind).0,
            Self::Dm(_, _, false) | Self::Person(..) => IconName::User,
            Self::Dm(_, _, true) => IconName::Users,
            Self::Server(_) => IconName::Server,
        }
    }
}

/// One JUMP TO result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpItem {
    /// The channel, DM, person or server name.
    pub label: SharedString,
    /// The channel's category, or nothing.
    pub detail: Option<SharedString>,
    /// Unread messages the user did not mute.
    pub unread: bool,
    /// Its unread mentions.
    pub mentions: u32,
    /// Where it leads.
    pub target: JumpTarget,
}

/// How well `name` matches the lowercase `query`: a prefix beats a word
/// start, which beats any other substring; `None` is no match.
fn rank(name: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    let (before, _) = name.split_once(query)?;
    Some(if before.is_empty() {
        0
    } else if before.ends_with([' ', '-', '_']) {
        1
    } else {
        2
    })
}

/// The [`rank`] of a DM: by its title, or by any name of someone in it.
fn dm_rank(dm: &DmEntry, query: &str) -> Option<u8> {
    let peers = (dm.row.peers.iter()).flat_map(|p| [&p.display_name, &p.username]);
    let names = peers.chain([&dm.title]);
    names.filter_map(|name| rank(name, query)).min()
}

/// The JUMP TO results for `query`: the open server's channels and DMs, then
/// people the user has no DM with, then the servers, each part ranked by
/// [`rank`] and then in the order the sidebar and the Direct panel have.
/// Without a query it is all of them but the open server itself, and no
/// people: the Direct panel lists those. Places then go by where the user
/// was last, then what is unread, so Enter goes back.
pub fn jump_results(query: &str, m: &ViewModels, cx: &App) -> Vec<JumpItem> {
    let query = query.trim().to_lowercase();
    let tree = m.shown_tree().read(cx);
    let (open, activity) = (tree.session(), m.activity.read(cx));
    let mut places: Vec<(u8, JumpItem)> = Vec::new();
    if let Some(session) = open {
        // What draws a mark: a muted conversation its mentions only, a voice
        // channel too.
        let marks = |id: ChannelId, voice: bool| {
            let (unread, mentions) = activity.unread(session, id);
            let quiet = voice || unread == 0 || m.muted(session, id, cx).is_some();
            (!quiet, mentions)
        };
        for group in tree.sidebar(m.sidebar_pins.read(cx)).iter() {
            for c in &group.channels {
                let Some(rank) = rank(&c.name, &query) else {
                    continue;
                };
                let voice = c.kind == ChannelKind::Voice;
                // Its own category, for a pinned channel too.
                let detail = match &c.category {
                    Some(name) => Some(SharedString::from(name.to_string())),
                    None => voice.then(|| Text::new(Key::VoiceCategory).resolve()),
                };
                let (unread, mentions) = marks(c.id, voice);
                let item = JumpItem {
                    label: SharedString::from(c.name.to_string()),
                    detail,
                    unread,
                    mentions,
                    target: JumpTarget::Channel(session, c.id, c.kind),
                };
                places.push((rank, item));
            }
        }
        for dm in m.direct.read(cx).entries(session) {
            let Some(rank) = dm_rank(dm, &query) else {
                continue;
            };
            let (unread, mentions) = marks(dm.id(), false);
            let item = JumpItem {
                label: SharedString::from(dm.title.to_string()),
                detail: None,
                unread,
                mentions,
                target: JumpTarget::Dm(session, dm.id(), dm.row.is_group),
            };
            places.push((rank, item));
        }
    }
    let mut people: Vec<(u8, JumpItem)> = Vec::new();
    if let Some(session) = open.filter(|_| !query.is_empty()) {
        let dms = m.direct.read(cx).entries(session);
        let singles = dms.iter().filter(|d| !d.row.is_group);
        let known: HashSet<UserId> = singles
            .flat_map(|d| d.row.peers.iter().map(|p| p.id))
            .collect();
        let me = m.servers.read(cx).user(session);
        let members = m.shown_members().read(cx);
        let shown = members.session() == Some(session);
        for p in members.members().iter().filter(|_| shown) {
            let fresh = Some(p.user) != me && !known.contains(&p.user);
            let Some(rank) = rank(&p.name, &query).filter(|_| fresh) else {
                continue;
            };
            let item = JumpItem {
                label: SharedString::from(p.name.to_string()),
                detail: None,
                unread: false,
                mentions: 0,
                target: JumpTarget::Person(session, p.user),
            };
            people.push((rank, item));
        }
    }
    let mut servers: Vec<(u8, JumpItem)> = Vec::new();
    for e in m.servers.read(cx).entries() {
        let session = (e.session).filter(|s| !query.is_empty() || open != Some(*s));
        let (Some(session), Some(rank)) = (session, rank(&e.name, &query)) else {
            continue;
        };
        let item = JumpItem {
            label: streamer::server_name(&e.name, &e.key, cx),
            detail: None,
            unread: e.unread,
            mentions: e.mentions,
            target: JumpTarget::Server(session),
        };
        servers.push((rank, item));
    }
    if let Some(session) = open.filter(|_| query.is_empty()) {
        let navigator = m.navigator.read(cx);
        let here = navigator.main_channel();
        let recent: Vec<ChannelId> = (navigator.recent(session).iter())
            .copied()
            .filter(|c| Some(*c) != here)
            .collect();
        for (rank, item) in &mut places {
            let channel = match item.target {
                JumpTarget::Channel(_, c, _) | JumpTarget::Dm(_, c, _) => c,
                JumpTarget::Person(..) | JumpTarget::Server(_) => continue,
            };
            let unread = item.unread || item.mentions > 0;
            *rank = recent
                .iter()
                .position(|c| *c == channel)
                .map_or(if unread { 100 } else { 101 }, |at| {
                    u8::try_from(at).unwrap_or(99)
                });
        }
    }
    // Stable: the order above holds within a rank.
    places.sort_by_key(|(rank, _)| *rank);
    people.sort_by_key(|(rank, _)| *rank);
    servers.sort_by_key(|(rank, _)| *rank);
    let all = places.into_iter().chain(people).chain(servers);
    all.map(|(_, i)| i).collect()
}

/// The list as it stands under the field: kept while the words and the
/// server stay the same, so that a new message cannot move a row away from
/// the pick or the pointer.
#[derive(Default)]
pub(crate) struct JumpList(RefCell<Option<(JumpKey, Rc<Vec<JumpItem>>)>>);

/// The field's text, the open server, and whether names are masked.
type JumpKey = (SharedString, Option<SessionId>, bool);

impl ServerShell {
    /// The results for the field's text.
    pub fn jump_results(&self, cx: &App) -> Rc<Vec<JumpItem>> {
        let m = self.models.read(cx);
        let open = m.shown_tree().read(cx).session();
        let key = (self.search.value(cx), open, streamer::on(cx));
        let mut kept = self.jump_list.0.borrow_mut();
        match &*kept {
            Some((k, items)) if *k == key => Rc::clone(items),
            _ => {
                let items = Rc::new(jump_results(&key.0, m, cx));
                *kept = Some((key, Rc::clone(&items)));
                items
            }
        }
    }

    /// The next look at the list builds it again.
    fn drop_jump_list(&self) {
        self.jump_list.0.take();
    }

    /// Ctrl+K: the search field takes the focus; a fresh focus starts
    /// from an empty field.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_mode != SearchMode::Jump {
            self.set_search_mode(SearchMode::Jump, window, cx);
            self.search.set_value("", window, cx);
        }
        if !self.search.is_focused(window, cx) {
            self.search_pick = 0;
            self.drop_jump_list();
            self.jump_scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.search.set_value("", window, cx);
        }
        self.search.focus(window, cx);
        cx.notify();
    }

    /// Opens result `index` (Enter or a click), then clears the field and
    /// gives the focus back to the composer.
    pub(crate) fn open_jump(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.jump_results(cx);
        let Some(item) = results
            .get(index.min(results.len().saturating_sub(1)))
            .cloned()
        else {
            return;
        };
        let m = self.models.read(cx);
        // Gone since the list was made: show what there is now.
        let now = jump_results(&self.search.value(cx), m, cx);
        if !now.iter().any(|i| i.target == item.target) {
            self.search_pick = 0;
            self.drop_jump_list();
            cx.notify();
            return;
        }
        let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
        let session = match item.target {
            JumpTarget::Channel(session, id, ChannelKind::Voice) => {
                // As a click on its row in the sidebar, which is for the
                // shown server.
                if navigator.read(cx).session() == Some(session) {
                    self.click_voice_channel(id, cx);
                }
                self.leave_search(window, cx);
                return;
            }
            JumpTarget::Person(session, user) => {
                // The client opens the DM; its popup follows.
                self.chat.open_dm(session, user, cx);
                self.leave_search(window, cx);
                return;
            }
            JumpTarget::Channel(s, ..) | JumpTarget::Dm(s, ..) | JumpTarget::Server(s) => s,
        };
        servers.update(cx, |s, cx| {
            if s.activate(session) {
                cx.notify();
            }
        });
        navigator.update(cx, |n, cx| {
            let changed = match item.target {
                JumpTarget::Channel(s, c, _) | JumpTarget::Dm(s, c, _) => n.open_channel(s, c),
                JumpTarget::Server(s) => n.open_server(s),
                JumpTarget::Person(..) => false,
            };
            if changed {
                cx.notify();
            }
        });
        self.leave_search(window, cx);
    }

    /// Escape in message-search mode: the focus goes back to the composer;
    /// the words stay in the field and the panel stays open. With results
    /// open the field stays for messages, so a click into it edits them.
    fn leave_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_panel.is_none() {
            self.set_search_mode(SearchMode::Jump, window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Clears the field and gives the focus back to the composer.
    pub(crate) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_pick = 0;
        self.search.set_value("", window, cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Up, Down and Escape while the field has the focus; they are taken
    /// before the field moves its caret.
    fn search_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        if self.search_mode == SearchMode::Messages {
            match k.key.as_str() {
                "down" if self.search_has_hits() => self.step_pick(1, cx),
                "up" if self.search_has_hits() => self.step_pick(-1, cx),
                "escape" => {
                    self.members_overlay = false;
                    self.sidebar_overlay = false;
                    self.leave_message_search(window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        // The row that searches the messages comes after the places.
        let places = self.jump_results(cx).len();
        let count = places + usize::from(self.offers_message_search(cx));
        self.search_pick = self.search_pick.min(count.saturating_sub(1));
        match k.key.as_str() {
            "down" if count > 0 => self.search_pick = (self.search_pick + 1) % count,
            "up" if count > 0 => self.search_pick = (self.search_pick + count - 1) % count,
            "escape" => {
                self.members_overlay = false;
                self.sidebar_overlay = false;
                self.leave_search(window, cx);
            }
            _ => return,
        }
        if self.search_pick < places {
            self.jump_scroll
                .scroll_to_item(self.search_pick, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// One result's row.
fn jump_row(
    i: usize,
    item: &JumpItem,
    picked: bool,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let me = me.clone();
    let marked = item.unread || item.mentions > 0;
    div()
        .id(("jump-result", i))
        .debug_selector(move || format!("jump-result-{i}"))
        .h(px(ROW_H))
        .w_full()
        .px(t.space.s3)
        .rounded(t.radius.sm)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .cursor_pointer()
        .when(picked, |d| d.bg(c.bg_active))
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(move |_, window, cx| {
            me.update(cx, |this, cx| this.open_jump(i, window, cx)).ok();
        })
        .child(
            icon(item.target.glyph())
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(c.header_primary)
                .when(marked, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(UserText::new(item.label.clone()).0),
        )
        .children(item.detail.clone().map(|d| {
            div()
                .flex_none()
                .max_w(px(120.))
                .truncate()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(UserText::new(d).0)
        }))
        .when(item.mentions > 0, |d| {
            d.child(count_pill(item.mentions, Pill::Mention, cx))
        })
        .when(item.unread && item.mentions == 0, |d| {
            d.child(
                div()
                    .debug_selector(move || format!("jump-unread-{i}"))
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .bg(c.header_primary),
            )
        })
        .into_any_element()
}

/// The heading over a part of the list.
pub(super) fn heading(key: Key, t: &ThemeTokens) -> gpui::Div {
    div()
        .px(t.space.s3)
        .py(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(Text::new(key).resolve().to_uppercase())
}

/// The field and, while it has the focus for jumping, the results under it.
pub fn search_field(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let focused = shell.search.is_focused(window, cx);
    // UI-10: below 900 px the field is an icon until it has the focus.
    let folded = !focused && ServerShell::fold(window) == super::shell::Fold::Narrow;
    let jumping = shell.search_mode == SearchMode::Jump;
    // A field that lost the focus with no results open is for jumping again.
    if !focused && !jumping && shell.search_panel.is_none() {
        cx.defer_in(window, |this, window, cx| {
            if !this.search.is_focused(window, cx) && this.search_panel.is_none() {
                this.set_search_mode(SearchMode::Jump, window, cx);
            }
        });
    }
    let results = if focused && jumping {
        shell.jump_results(cx)
    } else {
        shell.drop_jump_list();
        Rc::default()
    };
    let count = results.len();
    let messages = focused && jumping && shell.offers_message_search(cx);
    let last = (count + usize::from(messages)).saturating_sub(1);
    let pick = shell.search_pick.min(last);
    let me = cx.entity().downgrade();
    let rows = (count > 0).then(|| {
        let rows = uniform_list("jump-list", count, move |range, _, cx| {
            range
                .filter_map(|i| Some(jump_row(i, results.get(i)?, i == pick, &me, cx)))
                .collect()
        })
        .track_scroll(&shell.jump_scroll);
        barred_list(rows, &shell.jump_scroll, Bar::List).h(px(ROW_H * count.min(ROWS_SHOWN) as f32))
    });
    let empty = rows.is_none();
    let popup = (focused && jumping).then(|| {
        let list = deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .position(point(px(0.), px(0.)))
                .snap_to_window()
                .child(
                    popup(&t)
                        .id("jump-results")
                        .debug_selector(|| "jump-results".into())
                        .w(px(360.))
                        .p(t.space.s2)
                        .text_size(t.text.sm)
                        .child(heading(Key::SearchJumpTo, &t))
                        .children(rows)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .px(t.space.s3)
                                    .py(t.space.s2)
                                    .text_color(c.text_muted)
                                    .child(Text::new(Key::SearchNoResults).resolve()),
                            )
                        })
                        .children(message_search(shell, pick == count, cx)),
                ),
        )
        .with_priority(1);
        list.into_any_element()
    });
    let filters = (focused && !jumping)
        .then(|| super::search_suggest::filter_list(shell, cx))
        .flatten();
    // A place of its own: the field centers what stands in it, and a long
    // list would rise over the field.
    let below = |list| div().absolute().top(px(32.)).left_0().child(list);
    div()
        .id("search")
        .debug_selector(|| "search".into())
        .top_bar_control()
        .relative()
        .map(|d| {
            if folded {
                d.tooltip(tooltip(Text::new(Key::SearchJumpPlaceholder).resolve()))
                    .w(px(28.))
                    .flex_none()
                    .overflow_hidden()
                    .pl(px(6.))
                    .cursor_pointer()
            } else {
                d.w(px(360.)).flex_shrink(1.).min_w(px(120.)).pl(t.space.s3)
            }
        })
        .on_click(cx.listener(|this, _, window, cx| {
            // A click into the words of a message search edits them.
            if this.search_mode == SearchMode::Messages {
                this.focus_message_search(window, cx);
            } else {
                this.focus_search(window, cx);
            }
        }))
        .h(px(28.))
        .flex()
        .items_center()
        .gap(t.space.s1)
        .rounded(t.radius.sm)
        .bg(c.bg_input)
        .border_1()
        .border_color(if focused { c.accent } else { c.border_control })
        .text_size(t.text.sm)
        .capture_key_down(cx.listener(ServerShell::search_key))
        .child(
            icon(IconName::Search)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(shell.search.render_plain("search-input".into())),
        )
        .children(popup.or(filters).map(below))
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn a_prefix_beats_a_word_start_beats_a_substring() {
        assert_eq!(rank("General", "gen"), Some(0));
        assert_eq!(rank("dev-general", "gen"), Some(1));
        assert_eq!(rank("regenerate", "gen"), Some(2));
        assert_eq!(rank("random", "gen"), None);
    }
}
