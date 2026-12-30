//! Ctrl+K: a box in the middle of the window that goes to a channel, a direct
//! message, a person or another server. Up and Down pick, Enter opens (a
//! voice channel is joined), Escape, Ctrl+K again or a click beside it close.
//! Under the results a row searches the messages for what is typed, also with
//! Ctrl+Enter.
//!
//! The box follows the current client's
//! `features/navigation/QuickSwitcher.ts` and
//! `styles/app/quick-switch.css` (J3vb/OwnCord, AGPL-3.0).

mod results;

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    Keystroke, MouseButton, ParentElement as _, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, relative, uniform_list,
};
use owncord_client::types::{ChannelKind, SessionId};
use owncord_ui::kit::{IconName, TextField, icon};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Key, Text, Theme, UserText, streamer};

pub use results::{JumpItem, JumpTarget, jump_results};

use super::dm_bar::count_pill;
use super::dm_data::Pill;
use super::shell::ServerShell;

/// The box's width where the window has room for it, a result's height and
/// the space above the box as a part of the window's height.
const WIDTH: f32 = 480.;
const ROW_H: f32 = 36.;
const FROM_TOP: f32 = 0.2;

/// The box, open or not.
pub(crate) struct Switcher {
    pub(crate) field: TextField,
    pub(crate) open: bool,
    pick: usize,
    list: JumpList,
    scroll: UniformListScrollHandle,
}

/// The results as they stand: kept while their key stays the same, so that a
/// new message cannot move a row away from the pick or the pointer.
#[derive(Default)]
struct JumpList(RefCell<Option<(ListKey, Rc<Vec<JumpItem>>)>>);

/// The words, the server and streamer mode.
type ListKey = (SharedString, Option<SessionId>, bool);

impl Switcher {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        let placeholder = Text::new(Key::SearchJumpPlaceholder);
        Self {
            field: TextField::new(placeholder, false, window, cx),
            open: false,
            pick: 0,
            list: JumpList::default(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The words changed: the pick goes back to the first result.
    pub(crate) fn typed(&mut self) {
        self.pick = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

impl ServerShell {
    /// Whether the box of Ctrl+K is open.
    pub fn switcher_open(&self) -> bool {
        self.switcher.open
    }

    /// The text of its field (tests).
    pub fn switcher_text(&self, cx: &App) -> SharedString {
        self.switcher.field.value(cx)
    }

    /// The results for its text.
    pub fn jump_results(&self, cx: &App) -> Rc<Vec<JumpItem>> {
        let m = self.models.read(cx);
        let session = m.shown_tree().read(cx).session();
        let key = (self.switcher.field.value(cx), session, streamer::on(cx));
        let mut kept = self.switcher.list.0.borrow_mut();
        match &*kept {
            Some((k, items)) if *k == key => Rc::clone(items),
            _ => {
                let items = Rc::new(jump_results(&key.0, m, cx));
                *kept = Some((key, Rc::clone(&items)));
                items
            }
        }
    }

    /// Ctrl+K: opens the box with an empty field, or closes it.
    pub(crate) fn toggle_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.open {
            self.close_switcher(window, cx);
            return;
        }
        self.close_search(window, cx);
        self.close_popout(cx);
        self.members_overlay = false;
        self.sidebar_overlay = false;
        self.switcher.open = true;
        self.switcher.list.0.take();
        self.switcher.typed();
        self.switcher.field.set_value("", window, cx);
        self.switcher.field.focus(window, cx);
        cx.notify();
    }

    /// Closes the box; the composer gets the keyboard.
    pub(crate) fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.switcher.open) {
            return;
        }
        self.switcher.list.0.take();
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Whether the box ends with the row that searches the messages:
    /// something is typed, and a server is open to search.
    fn offers_message_search(&self, cx: &App) -> bool {
        !self.switcher.field.value(cx).trim().is_empty() && self.session(cx).is_some()
    }

    /// Enter in the field: opens the picked result, or searches the messages
    /// when that row is picked.
    pub(crate) fn submit_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let places = self.jump_results(cx).len();
        if self.switcher.pick >= places && self.offers_message_search(cx) {
            self.search_from_switcher(window, cx);
        } else {
            self.open_jump(self.switcher.pick, window, cx);
        }
    }

    /// Ctrl+Enter in the field; `false` leaves the key alone.
    pub(crate) fn switcher_search_key(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &k.modifiers;
        let ours = k.key == "enter" && m.secondary(cx) && !m.shift && !m.alt;
        if !ours
            || !self.switcher.open
            || !self.switcher.field.is_focused(window, cx)
            || self.switcher.field.is_composing(cx)
            || !self.offers_message_search(cx)
        {
            return false;
        }
        self.search_from_switcher(window, cx);
        true
    }

    /// The search window opens with the words, which it searches for.
    fn search_from_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.switcher.field.value(cx).trim().to_owned();
        self.switcher.open = false;
        self.open_search_with(words, window, cx);
    }

    /// Opens result `index` (Enter or a click) and closes the box.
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
        let now = jump_results(&self.switcher.field.value(cx), m, cx);
        if !now.iter().any(|i| i.target == item.target) {
            self.switcher.list.0.take();
            self.switcher.typed();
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
                self.close_switcher(window, cx);
                return;
            }
            JumpTarget::Person(session, user) => {
                // The client opens the DM; its popup follows.
                self.chat.open_dm(session, user, cx);
                self.close_switcher(window, cx);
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
        self.close_switcher(window, cx);
    }

    /// Up, Down, Tab and Escape while the box is open; they are taken before
    /// the field moves its caret.
    fn switcher_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        // The row that searches the messages comes after the results.
        let places = self.jump_results(cx).len();
        let count = places + usize::from(self.offers_message_search(cx));
        let pick = &mut self.switcher.pick;
        *pick = (*pick).min(count.saturating_sub(1));
        match k.key.as_str() {
            "down" if count > 0 => *pick = (*pick + 1) % count,
            "up" if count > 0 => *pick = (*pick + count - 1) % count,
            // The keyboard stays in the box.
            "tab" => {}
            "escape" => self.close_switcher(window, cx),
            _ => return,
        }
        if self.switcher.pick < places {
            let scroll = &self.switcher.scroll;
            scroll.scroll_to_item(self.switcher.pick, ScrollStrategy::Nearest);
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
    row(("jump-result", i), picked, cx)
        .debug_selector(move || format!("jump-result-{i}"))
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
                .when(marked, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(UserText::new(item.label.clone()).0),
        )
        .children(item.detail.clone().map(|d| {
            div()
                .flex_none()
                .max_w(px(140.))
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

fn row(id: impl Into<gpui::ElementId>, picked: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .id(id)
        .h(px(ROW_H))
        .w_full()
        .px(t.space.s4)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .text_color(c.text_normal)
        .cursor_pointer()
        .when(picked, |d| d.bg(c.bg_active))
        .hover(move |s| s.bg(c.bg_hover))
}

/// The row that searches the messages for what is typed.
fn message_row(words: &str, picked: bool, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    row("search-messages", picked, cx)
        .debug_selector(|| "search-messages".into())
        .border_t_1()
        .border_color(c.border)
        .on_click(cx.listener(|this, _, window, cx| this.search_from_switcher(window, cx)))
        .child(
            icon(IconName::Search)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(UserText::new(format!("\u{201c}{words}\u{201d}")).0),
        )
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(Key::SearchInServer).resolve()),
        )
        .into_any_element()
}

/// The results, or the line that there are none.
fn list(
    shell: &ServerShell,
    pick: usize,
    height: f32,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let results = shell.jump_results(cx);
    let count = results.len();
    if count == 0 {
        return div()
            .debug_selector(|| "jump-empty".into())
            .p(t.space.s4)
            .text_center()
            .text_color(t.colors.text_muted)
            .child(Text::new(Key::SearchNoResults).resolve())
            .into_any_element();
    }
    let me = cx.entity().downgrade();
    let rows = uniform_list("jump-list", count, move |range, _, cx| {
        range
            .filter_map(|i| Some(jump_row(i, results.get(i)?, i == pick, &me, cx)))
            .collect()
    })
    .track_scroll(&shell.switcher.scroll);
    let shown = (ROW_H * count as f32).min(height);
    barred_list(rows, &shell.switcher.scroll, Bar::List)
        .h(px(shown))
        .into_any_element()
}

/// The box over the window, `None` while it is closed.
pub(super) fn switcher(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    if !shell.switcher.open {
        return None;
    }
    let t = *Theme::of(cx);
    let c = t.colors;
    let height = f32::from(window.viewport_size().height);
    let count = shell.jump_results(cx).len();
    let messages = shell.offers_message_search(cx);
    let last = (count + usize::from(messages)).saturating_sub(1);
    let pick = shell.switcher.pick.min(last);
    let words = shell.switcher.field.value(cx).trim().to_owned();
    let field = div()
        .px(t.space.s4)
        .py(px(14.))
        .border_b_1()
        .border_color(c.border)
        .text_size(t.text.lg)
        .child(shell.switcher.field.render_plain("switcher-input".into()));
    let panel = div()
        .debug_selector(|| "switcher".into())
        .w(px(WIDTH))
        .max_w(relative(0.9))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(t.radius.lg)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .shadow_lg()
        .text_size(t.text.md)
        // A press on the box is not one beside it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_key_down(cx.listener(ServerShell::switcher_key))
        .child(field)
        .child(list(shell, pick, height * 0.5, cx))
        .when(messages, |d| {
            d.child(message_row(&words, pick == count, cx))
        });
    let scrim = div()
        .debug_selector(|| "switcher-scrim".into())
        .absolute()
        .inset_0()
        .occlude()
        .bg(c.bg_overlay)
        .pt(px(height * FROM_TOP))
        .flex()
        .justify_center()
        .items_start()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                // In the top bar a press that goes on moves the window.
                cx.stop_propagation();
                this.close_switcher(window, cx);
            }),
        )
        .child(panel)
        .child(owncord_ui::toast::under_dialog());
    Some(scrim.into_any_element())
}
