//! One open conversation: its message list with the NEW line, the unread
//! bar, the back-to-newest button and Jump to Present (design UI-51). The
//! main pane and the DM popup each show one.
//!
//! It is its own view, so what a scroll changes (the button, its count)
//! redraws the conversation and not the shell.

mod bars;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString,
    StyleRefinement, Styled as _, Subscription, Task, WeakEntity, Window, div,
};
use owncord_client::types::{ChannelId, MessageId, MessageKey, SessionId, WindowKey};
use owncord_ui::{MessageList, MessageListEvent, OverlayHost};
use owncord_viewmodel::{Date, OpenAt, ViewModels, Visit};

use super::messages::Names;
use super::shell::ServerShell;
use super::upload_tray::UploadTray;
use crate::ChatActions;

/// How long the reader's place in unread messages gathers before the client
/// marks it: at most one mark in this time while scrolling.
const SEEN_AFTER: Duration = Duration::from_secs(1);

/// What the shell shares with the panes that show a conversation.
#[derive(Clone)]
pub(crate) struct PaneShared {
    pub(crate) names: Names,
    pub(crate) today: Rc<Cell<Date>>,
    /// The window's dialogs.
    pub(crate) overlay: Entity<OverlayHost>,
}

/// Gives the keyboard to the message box of a pane that opened, or to a
/// dialog that is open over it until that closes: a dialog may stay open over
/// a change of place, which a click on a notification brings.
pub(crate) fn focus_box(
    overlay: &Entity<OverlayHost>,
    tray: &Entity<UploadTray>,
    window: &mut Window,
    cx: &mut App,
) {
    let back = tray.read(cx).box_handle(cx);
    if !overlay.update(cx, |o, _| o.return_to(back)) {
        tray.update(cx, |t, cx| t.focus_box(window, cx));
    }
}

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
    pub(crate) names: Names,
    pub(crate) today: Rc<Cell<Date>>,
    /// The shell, where the list is drawn again only when something its
    /// rows show changed (the main pane's). Weak: the shell holds the
    /// conversation, and a strong handle would keep a closed window's alive.
    pub(crate) cached: Option<WeakEntity<ServerShell>>,
}

/// Whether the viewer marked a message unread on this visit. Scrolling reads
/// nothing until the conversation is read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marked {
    No,
    /// The server was asked.
    Asked,
    /// It agreed; the counters follow.
    Done,
    /// The counters say so too.
    Unread,
}

/// One open conversation.
pub(crate) struct Conversation {
    parts: ConversationParts,
    visit: Visit,
    reading: bool,
    /// The newest message seen short of the end, not marked yet.
    seen: Option<MessageId>,
    seen_timer: Option<Task<()>>,
    /// [`Self::leave`] ran.
    left: bool,
    marked: Marked,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ConversationEvent> for Conversation {}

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
                if this.visit.placed() {
                    this.counters_moved(cx);
                } else {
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
        cx.on_release(Self::leave).detach();
        let mut this = Self {
            parts,
            visit: Visit::new(),
            reading: false,
            seen: None,
            seen_timer: None,
            left: false,
            marked: Marked::No,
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
            .and_then(|_| {
                let places = p.models.read(cx).places.clone();
                places.update(cx, |all, _| all.take(p.session, p.channel))
            })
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
    fn mark_seen(&mut self, cx: &mut App) {
        let Some(id) = self.seen.take().filter(|_| self.marked == Marked::No) else {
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
    /// It closes with its window (to the tray) as well.
    pub(crate) fn leave(&mut self, cx: &mut App) {
        if std::mem::replace(&mut self.left, true) {
            return;
        }
        if self.looked_at(cx) {
            self.mark_seen(cx);
        }
        let p = &self.parts;
        let list = p.list.read(cx);
        let place = list
            .anchor()
            .filter(|_| self.visit.placed() && self.visit.attached() && list.away());
        let m = p.models.read(cx);
        if m.servers.read(cx).entry(p.session).is_some() {
            let places = m.places.clone();
            places.update(cx, |all, _| all.set(p.session, p.channel, place));
        }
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

    /// The viewer marks `message` unread: nothing seen on this visit counts
    /// any more, before the mark or after it, and the NEW line and the bar go
    /// to it.
    pub(crate) fn mark_unread(&mut self, message: MessageId, cx: &mut Context<Self>) {
        self.seen = None;
        self.marked = Marked::Asked;
        self.visit.mark_unread(message);
        self.follow(cx);
    }

    /// The answer to [`Self::mark_unread`].
    pub(crate) fn marked_unread(&mut self, message: MessageId, done: bool, cx: &mut Context<Self>) {
        if self.marked == Marked::Asked {
            self.marked = if done { Marked::Done } else { Marked::No };
        }
        self.visit.marked_unread(message, done);
        self.follow(cx);
    }

    /// What was marked unread counts as read again (the viewer wrote here,
    /// or read it on another device): the bar goes.
    fn counters_moved(&mut self, cx: &mut Context<Self>) {
        match (self.marked, self.unread(cx)) {
            (Marked::Done, true) => self.marked = Marked::Unread,
            (Marked::Unread, false) => {
                self.marked = Marked::No;
                self.visit.dismiss();
                cx.notify();
            }
            _ => {}
        }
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
        let marked = std::mem::replace(&mut self.marked, Marked::No);
        self.visit.dismiss();
        self.show_newest(cx);
        if marked != Marked::No || self.unread(cx) {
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
