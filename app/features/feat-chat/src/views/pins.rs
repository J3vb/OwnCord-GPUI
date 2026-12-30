//! The pinned messages (UI-29): a pop-out over the member list (UI-80),
//! opened by the top bar's pin button for the main pane's channel. Each card
//! shows the author, the date, Unpin (where the viewer
//! may pin) and the text. The list is read when the panel opens, again on
//! every pin change in the channel and after a reconnect. A thread's pinned
//! messages drop down over the thread (UI-76), with the same cards. Both leave
//! out the messages of blocked people and say so (UI-190).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::types::{ChannelId, MessageId, MessageRow, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{ConnectionBadge, Popout, ShownAgain};

use super::messages::Revealed;
use super::popout::{Body, Frame, most_height, popout};
use super::shell::ServerShell;

mod blocked;
mod card;
mod card_text;
mod in_view;
mod retry;

use blocked::Shown;
use card::card;
pub(super) use in_view::PinLine;
use in_view::{LEAST_CARD, cards_in_view, thread_pins_title};

/// The most height of a thread's pinned messages.
const THREAD_PINS: f32 = 440.;

/// A list of pinned messages being shown.
pub(crate) struct PinsList {
    slot: Slot,
    session: SessionId,
    channel: ChannelId,
    /// `None` until the first read lands.
    rows: Option<Rc<[Arc<MessageRow>]>>,
    /// The blocked people whose messages show all the same.
    shown_again: ShownAgain,
    /// The last read failed.
    failed: bool,
    /// Spoilers opened in the list.
    revealed: Revealed,
    /// The channel's pin change count the last read started at.
    seen: u64,
    /// The session was connected at the last look.
    connected: bool,
    ticket: u64,
    _read: Task<()>,
}

/// Which list of pinned messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The pop-out's, of the main pane's channel.
    Channel,
    /// The one over the open thread.
    Thread,
}

impl ServerShell {
    /// Opens the pins, or leaves them open (a pin row's link).
    pub(crate) fn open_pins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        if nav.popout_channel(Popout::Pins).is_none() {
            self.toggle_popout(Popout::Pins, window, cx);
        }
    }

    /// A pin card's Jump: closes the lists and shows the message.
    fn jump_to_pin(&mut self, channel: ChannelId, message: MessageId, cx: &mut Context<Self>) {
        self.close_popout(cx);
        self.close_thread_pins(cx);
        self.jump_to(channel, message, cx);
    }

    /// Closes the thread; `false` when none was open.
    pub(crate) fn close_thread(&mut self, cx: &mut Context<Self>) -> bool {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let closed = n.close_thread();
            if closed {
                cx.notify();
            }
            closed
        })
    }

    /// The pinned messages shown, `None` while they are closed or the
    /// first read has not landed (tests).
    pub fn pins(&self) -> Option<Vec<Arc<MessageRow>>> {
        let rows = self.pins.as_ref().and_then(|p| p.rows.as_ref());
        rows.map(|r| r.to_vec())
    }

    /// The pinned messages of the open thread, while their list is open and
    /// read (tests).
    pub fn thread_pins(&self) -> Option<Vec<Arc<MessageRow>>> {
        let rows = self.thread_pins.as_ref().and_then(|p| p.rows.as_ref());
        rows.map(|r| r.to_vec())
    }

    /// Opens or closes the open thread's pinned messages (its pin button).
    pub(crate) fn toggle_thread_pins(&mut self, cx: &mut Context<Self>) {
        if !self.close_thread_pins(cx) {
            self.open_thread_pins(cx);
        }
    }

    /// Opens them, or leaves them open (a pin row's link).
    pub(crate) fn open_thread_pins(&mut self, cx: &mut Context<Self>) {
        self.thread_pins_of = self.models.read(cx).navigator.read(cx).thread_panel();
        self.sync_pins(cx);
        cx.notify();
    }

    /// Closes them. Returns whether they were open.
    pub(crate) fn close_thread_pins(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.thread_pins_of.take().is_some();
        self.thread_pins = None;
        if open {
            cx.notify();
        }
        open
    }

    fn slot(&mut self, slot: Slot) -> &mut Option<PinsList> {
        match slot {
            Slot::Channel => &mut self.pins,
            Slot::Thread => &mut self.thread_pins,
        }
    }

    /// Reads a list whose read failed again (its Retry).
    fn retry_pins(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let Some(p) = self.slot(slot).as_ref().filter(|p| p.failed) else {
            return;
        };
        let (session, channel, seen, connected) = (p.session, p.channel, p.seen, p.connected);
        self.read_pins(slot, session, channel, seen, connected, cx);
        cx.notify();
    }

    /// Follows the navigator, the pin changes and the connection: reads
    /// the pins when their list opens, when its channel's pins changed and
    /// when the session connects again.
    pub(crate) fn sync_pins(&mut self, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let (channel, thread) = (nav.popout_channel(Popout::Pins), nav.thread_panel());
        // Another thread, or none: the list of the last one is closed.
        self.thread_pins_of = self.thread_pins_of.filter(|t| Some(*t) == thread);
        let thread = self.thread_pins_of;
        self.sync_slot(Slot::Channel, channel, cx);
        self.sync_slot(Slot::Thread, thread, cx);
    }

    fn sync_slot(&mut self, slot: Slot, channel: Option<ChannelId>, cx: &mut Context<Self>) {
        let session = self.session(cx);
        let (Some(channel), Some(session)) = (channel, session) else {
            *self.slot(slot) = None;
            return;
        };
        let m = self.models.read(cx);
        let count = m.pins.read(cx).count(session, channel);
        let connected = m
            .servers
            .read(cx)
            .entry(session)
            .is_some_and(|e| e.badge == ConnectionBadge::Connected);
        let list = self.slot(slot);
        let stale = match list.as_mut() {
            Some(p) if p.session == session && p.channel == channel => {
                let back = connected && !p.connected;
                p.connected = connected;
                p.seen != count || back
            }
            _ => {
                *list = None;
                true
            }
        };
        if stale {
            self.read_pins(slot, session, channel, count, connected, cx);
        }
    }

    fn read_pins(
        &mut self,
        slot: Slot,
        session: SessionId,
        channel: ChannelId,
        seen: u64,
        connected: bool,
        cx: &mut Context<Self>,
    ) {
        self.pins_ticket += 1;
        let ticket = self.pins_ticket;
        let read = self.chat.load_pins(session, channel, cx);
        let task = cx.spawn(async move |this, cx| {
            let rows = read.await.map(Rc::from);
            this.update(cx, |s, cx| {
                // A read that a newer one replaced lands nowhere.
                if let Some(p) = s.slot(slot).as_mut().filter(|p| p.ticket == ticket) {
                    p.failed = rows.is_none();
                    if rows.is_some() {
                        p.rows = rows;
                    }
                    cx.notify();
                }
            })
            .ok();
        });
        let list = self.slot(slot);
        let (rows, revealed, shown_again) = list
            .take()
            .filter(|p| p.session == session && p.channel == channel)
            .map(|p| (p.rows, p.revealed, p.shown_again))
            .unwrap_or_default();
        *list = Some(PinsList {
            slot,
            session,
            channel,
            rows,
            shown_again,
            failed: false,
            revealed,
            seen,
            connected,
            ticket,
            _read: task,
        });
    }

    /// Unpins `row` (a card's Unpin). The card stays until the server's
    /// pin broadcast reads the list again, so a refused unpin leaves it.
    fn unpin(&mut self, row: &MessageRow, cx: &mut Context<Self>) {
        if let Some(message) = row.server_id() {
            self.set_pinned(row.channel, message, false, cx);
        }
    }
}

/// The channel's pinned messages in their pop-out, or `None` while it is
/// closed.
pub(crate) fn pins_popout(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let list = shell.pins.as_ref()?;
    let held = &shell.popout_rows;
    // The arrows have no row to go to here: a card has buttons.
    held.keys.begin();
    held.keys.end(None);
    let shown = list.shown(shell.models.read(cx).blocks.read(cx));
    let count = shown.rows.len();
    let fill = px(LEAST_CARD) * count >= most_height(window, cx);
    let lines = || shown.lines(Slot::Channel);
    let in_view = (held.pins).in_view(fill, lines, held.keys.scroll(), window, cx);
    let body = match in_view {
        Some(drawn) => {
            let edge = Theme::of(cx).space.s2;
            cards_in_view(drawn, list.slot, shown, edge, cx)
        }
        None => Body::Whole(cards(shell, list, shown, window, cx)),
    };
    let frame = Frame {
        id: "pins-panel",
        icon: IconName::Pin,
        title: Key::PinsTitle,
        close: Key::PinsClose,
        count: list.rows.as_ref().map(|_| count),
    };
    Some(popout(shell, frame, body, window, cx))
}

/// The cards of `shown` in `list`, or the line that stands for them.
fn cards(
    shell: &ServerShell,
    list: &PinsList,
    shown: Shown,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Vec<AnyElement> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let note = |key: Key, id: &'static str| {
        div()
            .debug_selector(move || id.into())
            .p(t.space.s4)
            .text_align(gpui::TextAlign::Center)
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(Text::new(key).resolve())
            .into_any_element()
    };
    let mut body = match &list.rows {
        Some(rows) if rows.is_empty() => vec![empty(cx)],
        Some(_) => Vec::new(),
        None if list.failed => {
            let failed = note(Key::PinsLoadFailed, "pins-failed");
            vec![failed, retry::retry_button(list.slot, cx)]
        }
        None => vec![retry::loading(cx)],
    };
    for (ix, row) in shown.rows.iter().enumerate() {
        body.push(card(shell, list, row, ix, window.scale_factor(), cx));
    }
    body.extend(blocked::line(list.slot, shown.left_out, cx));
    body
}

/// What a channel without pins says, as the current client does.
fn empty(cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .debug_selector(|| "pins-empty".into())
        .px(px(20.))
        .py(px(40.))
        .flex()
        .flex_col()
        .items_center()
        .gap(t.space.s4)
        .text_align(gpui::TextAlign::Center)
        .text_color(t.colors.text_muted)
        .child(icon(IconName::Pin).size(px(20.)).opacity(0.4))
        .child(Text::new(Key::PinsEmpty).resolve())
        .into_any_element()
}

/// The open thread's pinned messages, dropped down under its header over the
/// messages, or `None` while they are closed. A press beside them closes them.
pub(crate) fn thread_pins(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let list = shell.thread_pins.as_ref()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let held = &shell.popout_rows;
    let shown = list.shown(shell.models.read(cx).blocks.read(cx));
    let fill = px(LEAST_CARD) * shown.rows.len() >= px(THREAD_PINS);
    let lines = || shown.lines(Slot::Thread);
    let scroll = &held.thread_pins_scroll;
    let in_view = (held.thread_pins).in_view(fill, lines, scroll, window, cx);
    let body = match in_view {
        Some(drawn) => cards_in_view(drawn, list.slot, shown, t.space.s3, cx),
        None => Body::Whole(cards(shell, list, shown, window, cx)),
    };
    Some(
        div()
            .id("thread-pins-cover")
            .debug_selector(|| "thread-pins-cover".into())
            .absolute()
            .top(t.layout.header_height)
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .p(t.space.s3)
            .flex()
            .flex_col()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.close_thread_pins(cx);
                }),
            )
            .child(
                div()
                    .id("thread-pins")
                    .debug_selector(|| "thread-pins".into())
                    .occlude()
                    .min_h_0()
                    .rounded(t.radius.md)
                    .bg(c.bg_tertiary)
                    .border_1()
                    .border_color(c.border_strong)
                    .shadow_lg()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .map(|d| match body {
                        Body::Whole(cards) => d
                            .max_h(px(THREAD_PINS))
                            .overflow_y_scroll()
                            .p(t.space.s3)
                            .flex()
                            .flex_col()
                            .gap(t.space.s2)
                            .child(thread_pins_title(cx))
                            .children(cards)
                            .with_bar_of(scroll, Bar::List)
                            .into_any_element(),
                        Body::InView(list) => d.h(px(THREAD_PINS)).child(*list).into_any_element(),
                    }),
            )
            .into_any_element(),
    )
}
