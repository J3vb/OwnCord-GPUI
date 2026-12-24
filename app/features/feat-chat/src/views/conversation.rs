//! One open conversation: its message list with the NEW line, the unread
//! bar, the back-to-newest button and Jump to Present (design UI-51). The
//! main pane, the thread panel and the DM popup each show one.
//!
//! It is its own view, so what a scroll changes (the button, its count)
//! redraws the conversation and not the shell.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, MessageId, MessageKey, SessionId, WindowKey};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Anchor, Key, MessageList, MessageListEvent, Text, Theme, time_text};
use owncord_viewmodel::{Date, OpenAt, UnreadBar, ViewModels, Visit};

use super::messages::Names;
use super::shell::ServerShell;
use crate::ChatActions;

/// How long the reader's place in unread messages gathers before the client
/// marks it: at most one mark in this time while scrolling.
const SEEN_AFTER: Duration = Duration::from_secs(1);

/// The server caps an unread count here; it shows as "99+".
const COUNT_CAP: u32 = 100;

/// Where the reader left each conversation this run, by message.
pub(crate) type Places = Rc<RefCell<HashMap<(SessionId, ChannelId), Anchor>>>;

/// The message the NEW line sits above, shared with the row renderer.
pub(crate) type NewLine = Rc<Cell<Option<MessageId>>>;

/// What the owner of a conversation follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConversationEvent {
    /// Whether the conversation is being read changed: it opened where it
    /// should, and its newest message is in view.
    Reading(bool),
}

/// What a conversation is made of.
pub(crate) struct ConversationParts {
    pub(crate) models: Entity<ViewModels>,
    pub(crate) chat: Rc<dyn ChatActions>,
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) list: Entity<MessageList>,
    pub(crate) line: NewLine,
    pub(crate) places: Places,
    pub(crate) names: Names,
    pub(crate) today: Rc<Cell<Date>>,
    /// The shell, where the list is drawn again only when something its
    /// rows show changed (the main pane's). Weak: the shell holds the
    /// conversation, and a strong handle would keep a closed window's alive.
    pub(crate) cached: Option<WeakEntity<ServerShell>>,
}

/// One open conversation.
pub(crate) struct Conversation {
    parts: ConversationParts,
    visit: Visit,
    reading: bool,
    /// The newest message seen short of the end, not marked yet.
    seen: Option<MessageId>,
    seen_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ConversationEvent> for Conversation {}

fn count_text(count: u32) -> String {
    if count >= COUNT_CAP {
        "99+".into()
    } else {
        count.to_string()
    }
}

impl Conversation {
    pub(crate) fn new(parts: ConversationParts, cx: &mut Context<Self>) -> Self {
        let m = parts.models.read(cx);
        let (activity, navigator) = (m.activity.clone(), m.navigator.clone());
        let rows = parts.list.read(cx).window().clone();
        // The list follows its window first (it subscribed first), so its
        // rows are this window's when the visit is placed.
        let mut subscriptions = vec![
            cx.observe(&rows, |this, _, cx| this.follow(cx)),
            cx.observe(&activity, |this, _, cx| {
                if !this.visit.placed() {
                    this.follow(cx);
                }
            }),
            // What was seen while the window was not looked at counts once
            // it is.
            cx.observe(&navigator, |this, _, cx| this.mark_later(cx)),
            cx.subscribe(&parts.list, |this, _, ev, cx| this.on_list(*ev, cx)),
        ];
        // A cached list hears of nothing by itself (G-781).
        if let Some(shell) = parts.cached.as_ref().and_then(WeakEntity::upgrade) {
            let stale = |this: &mut Self, cx: &mut Context<Self>| {
                this.parts.list.update(cx, |_, cx| cx.notify());
            };
            subscriptions.extend(ViewModels::observe_all(&parts.models, cx, stale));
            subscriptions.push(cx.observe(&shell, move |this, _, cx| stale(this, cx)));
            subscriptions.push(cx.observe_self(stale));
        }
        let mut this = Self {
            parts,
            visit: Visit::new(),
            reading: false,
            seen: None,
            seen_timer: None,
            _subscriptions: subscriptions,
        };
        this.follow(cx);
        this
    }

    /// Whether the conversation is being read (its newest message is in
    /// view, and it opened where it should).
    pub(crate) fn reading(&self) -> bool {
        self.reading
    }

    /// The unread bar's text now.
    pub(crate) fn bar_text(&self, cx: &App) -> Option<SharedString> {
        self.visit.bar().map(|b| self.bar_label(b, cx))
    }

    /// Whether a message that arrived below the reader mentions them.
    fn mentioned_below(&self, cx: &App) -> bool {
        let names = self.parts.names.borrow();
        let rows = self.parts.list.read(cx).window().read(cx);
        (self.visit).any_below(rows, names.viewer(), |r| names.mentions_viewer(&r.mentions))
    }

    /// The message under the NEW line.
    pub(crate) fn new_line(&self) -> Option<MessageId> {
        self.visit.line()
    }

    /// Follows the rows, and opens the conversation once they are here: at
    /// the NEW line, else where the reader left it, else at the end.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let p = &self.parts;
        let m = p.models.read(cx);
        let me = m.servers.read(cx).user(p.session);
        if let Some(row) = m.activity.read(cx).unread_row(p.session, p.channel) {
            self.visit.counters(row);
        }
        let before = (self.visit.bar(), self.visit.below(), self.visit.attached());
        let old_line = self.visit.line();
        let rows = p.list.read(cx).window().clone();
        let open = self.visit.follow(rows.read(cx), me);
        let line = self.visit.line();
        if line != old_line {
            p.line.set(line);
            rows.update(cx, |w, cx| {
                if w.set_new_line(line) {
                    cx.notify();
                }
            });
            p.list.update(cx, |l, cx| {
                for id in [old_line, line].into_iter().flatten() {
                    l.remeasure_key(MessageKey::Server(id), cx);
                }
            });
        }
        // Taken either way: a place from before new messages arrived is not
        // used later.
        let place = open
            .and_then(|_| p.places.borrow_mut().remove(&(p.session, p.channel)))
            .filter(|_| self.visit.attached());
        match open {
            Some(OpenAt::Line(key)) => p.list.update(cx, |l, cx| l.open_at(key, cx)),
            Some(OpenAt::End) => {
                if let Some(place) = place {
                    p.list.update(cx, |l, cx| l.return_to(place, cx));
                }
            }
            Some(OpenAt::Jump) | None => {}
        }
        self.set_reading(cx);
        if before != (self.visit.bar(), self.visit.below(), self.visit.attached()) {
            cx.notify();
        }
    }

    fn set_reading(&mut self, cx: &mut Context<Self>) {
        let at_end = self.visit.placed() && self.parts.list.read(cx).at_bottom();
        if at_end == self.reading {
            return;
        }
        self.reading = at_end;
        self.visit.set_at_end(at_end);
        if at_end {
            // The panes say it is read to its end.
            self.seen = None;
        }
        cx.emit(ConversationEvent::Reading(at_end));
        cx.notify();
    }

    fn on_list(&mut self, ev: MessageListEvent, cx: &mut Context<Self>) {
        match ev {
            MessageListEvent::AtBottom(_) => {
                self.set_reading(cx);
                self.follow(cx);
            }
            MessageListEvent::Away(_) => cx.notify(),
            MessageListEvent::Seen(id) => {
                self.seen = self.seen.max(Some(id));
                self.mark_later(cx);
            }
            _ => {}
        }
    }

    /// Whether someone looks at the conversation: the window has the focus
    /// and Settings do not cover it.
    fn looked_at(&self, cx: &App) -> bool {
        let nav = self.parts.models.read(cx).navigator.read(cx);
        nav.window_focused() && nav.settings().is_none()
    }

    fn mark_later(&mut self, cx: &mut Context<Self>) {
        if self.seen.is_none() || self.seen_timer.is_some() || !self.looked_at(cx) {
            return;
        }
        self.seen_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEEN_AFTER).await;
            this.update(cx, |this, cx| {
                this.seen_timer = None;
                if this.looked_at(cx) {
                    this.mark_seen(cx);
                }
            })
            .ok();
        }));
    }

    /// Marks the conversation read as far as it was seen, when that is
    /// further than the read pointer.
    fn mark_seen(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.seen.take() else {
            return;
        };
        let p = &self.parts;
        let row = p
            .models
            .read(cx)
            .activity
            .read(cx)
            .unread_row(p.session, p.channel);
        // Without unread messages the scroll is through old ones.
        if row.is_some_and(|r| r.unread > 0 && r.last_read < Some(id)) {
            let (chat, session, channel) = (Rc::clone(&p.chat), p.session, p.channel);
            chat.mark_seen(session, channel, id, cx);
        }
    }

    /// The conversation closes: what was seen is marked, and the reader's
    /// place is kept unless it is the end.
    pub(crate) fn leave(&mut self, cx: &mut Context<Self>) {
        if self.looked_at(cx) {
            self.mark_seen(cx);
        }
        let p = &self.parts;
        let at = (p.session, p.channel);
        let list = p.list.read(cx);
        let place = list
            .anchor()
            .filter(|_| self.visit.placed() && self.visit.attached() && list.away());
        let m = p.models.read(cx);
        let mut places = p.places.borrow_mut();
        places.retain(|(session, _), _| m.servers.read(cx).entry(*session).is_some());
        match place {
            Some(place) => places.insert(at, place),
            None => places.remove(&at),
        };
    }

    /// Goes to the newest message and follows it (the button, Mark as read,
    /// Escape, the viewer's own send).
    pub(crate) fn show_newest(&mut self, cx: &mut Context<Self>) {
        let p = &self.parts;
        p.list.update(cx, MessageList::scroll_to_end);
        if !self.visit.attached() {
            let (chat, session, channel) = (Rc::clone(&p.chat), p.session, p.channel);
            chat.jump_to_present(session, WindowKey(channel), cx);
        }
    }

    /// The viewer sent a message: it scrolls into view. The client itself
    /// swaps rows deep in history for the newest.
    pub(crate) fn show_sent(&mut self, cx: &mut Context<Self>) {
        self.parts.list.update(cx, MessageList::scroll_to_end);
    }

    /// The viewer marks a message unread: nothing seen before counts any
    /// more.
    pub(crate) fn forget_seen(&mut self) {
        self.seen = None;
    }

    /// Whether the counters name anything unread here.
    fn unread(&self, cx: &App) -> bool {
        let p = &self.parts;
        let activity = p.models.read(cx).activity.read(cx);
        (activity.unread_row(p.session, p.channel)).is_some_and(|r| r.unread > 0 || r.mentions > 0)
    }

    /// Mark as read: the bar goes, and the newest message shows. The mark is
    /// asked for too: showing it reads nothing in a conversation the viewer
    /// marked unread.
    pub(crate) fn mark_read(&mut self, cx: &mut Context<Self>) {
        self.visit.dismiss();
        self.show_newest(cx);
        if self.unread(cx) {
            let (chat, session, channel) = {
                let p = &self.parts;
                (Rc::clone(&p.chat), p.session, p.channel)
            };
            chat.mark_read(session, vec![channel], cx);
        }
        cx.notify();
    }

    /// Escape: [`Self::mark_read`] when there is something to go back to, or
    /// the conversation shows its end and still counts as unread.
    pub(crate) fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        let away = self.parts.list.read(cx).away() || !self.visit.attached();
        let back = self.visit.placed() && (away || self.unread(cx));
        if self.visit.bar().is_none() && !back {
            return false;
        }
        self.mark_read(cx);
        true
    }

    fn bar_label(&self, bar: UnreadBar, cx: &App) -> SharedString {
        let count = count_text(bar.count);
        let Some(since) = bar.since else {
            return Text::new(Key::UnreadMany).arg("count", count).resolve();
        };
        let today = self.parts.today.get();
        let times = self.parts.models.read(cx).times.read(cx);
        // The clock alone reads best for today.
        let time = if since.date() == today {
            times.clock(since).into()
        } else {
            time_text(times.time_label(since, today))
        };
        let key = if bar.count == 1 {
            Key::UnreadSinceOne
        } else {
            Key::UnreadSince
        };
        Text::new(key)
            .arg("count", count)
            .arg("time", time)
            .resolve()
    }

    fn unread_bar(&self, bar: UnreadBar, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .debug_selector(|| "unread-bar".into())
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s1)
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s2)
            .bg(t.colors.accent)
            .text_color(t.colors.on_accent)
            .text_size(t.text.sm)
            .child(div().min_w_0().truncate().child(self.bar_label(bar, cx)))
            .child(
                owncord_ui::pressable_on(div().id("unread-mark-read"), t.colors.on_accent)
                    .debug_selector(|| "unread-mark-read".into())
                    .flex_none()
                    .cursor_pointer()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new(Key::UnreadMarkRead).resolve())
                    .on_click(cx.listener(|this, _, _, cx| this.mark_read(cx))),
            )
            .into_any_element()
    }

    fn newest_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let below = self.visit.below();
        // Red when one of them mentions the viewer.
        let (fill, text, name) = if self.mentioned_below(cx) {
            (c.danger_fill, c.on_fill, "to-newest-mentions")
        } else {
            (c.accent, c.on_accent, "to-newest-count")
        };
        owncord_ui::pressable(div().id("to-newest"), cx)
            .debug_selector(|| "to-newest".into())
            .absolute()
            .bottom(t.space.s2)
            .right(t.space.s4)
            .size(px(40.))
            .rounded_full()
            .bg(c.bg_tertiary)
            .text_color(c.text_muted)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .tooltip(tooltip(Text::new(Key::ToNewest).resolve()))
            .on_click(cx.listener(|this, _, _, cx| this.show_newest(cx)))
            .child(owncord_ui::edge(c.border, px(20.)))
            .child(icon(IconName::ArrowDown).size(px(18.)))
            .when(below > 0, |d| {
                d.child(
                    div()
                        .debug_selector(move || name.into())
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .min_w(px(18.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded_full()
                        .bg(fill)
                        .text_color(text)
                        .text_size(t.text.xxs)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(count_text(below)),
                )
            })
            .into_any_element()
    }

    fn present_pill(cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .absolute()
            .bottom(t.space.s2)
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                owncord_ui::pressable_on(div().id("jump-present"), t.colors.on_accent)
                    .debug_selector(|| "jump-present".into())
                    .px(px(14.))
                    .py(px(6.))
                    .rounded_full()
                    .bg(c.accent)
                    .hover(move |s| s.bg(c.accent_hover))
                    .text_color(c.on_accent)
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(t.space.s1)
                    .cursor_pointer()
                    .occlude()
                    .child(Text::new(Key::JumpToPresent).resolve())
                    .child(icon(IconName::ArrowDown).size(px(14.)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_newest(cx))),
            )
            .into_any_element()
    }
}

impl Render for Conversation {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.visit.bar().map(|b| self.unread_bar(b, cx));
        let away = self.visit.placed() && self.parts.list.read(cx).away();
        let button = away.then(|| self.newest_button(cx));
        let detached = self.visit.placed() && !self.visit.attached();
        let pill = detached.then(|| Self::present_pill(cx));
        // The bar takes its own space: the message the visit opens at, right
        // under it, is never covered.
        div().size_full().flex().flex_col().children(bar).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(if self.parts.cached.is_some() {
                    let full = StyleRefinement::default().size_full();
                    self.parts.list.clone().cached(full).into_any_element()
                } else {
                    self.parts.list.clone().into_any_element()
                })
                .children(button)
                .children(pill),
        )
    }
}
