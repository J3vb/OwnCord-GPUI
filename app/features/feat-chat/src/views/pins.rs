//! The pinned messages (UI-29): a pop-out over the member list (UI-80),
//! opened by the top bar's pin button for the main pane's channel. Each card
//! shows the author, the date, Unpin (where the viewer
//! may pin) and the text. The list is read when the panel opens, again on
//! every pin change in the channel and after a reconnect. A thread's pinned
//! messages drop down over the thread (UI-76), with the same cards.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, MessageId, MessageRow, SessionId};
use owncord_services::Spot;
use owncord_ui::Avatar;
use owncord_ui::components::AuthorTag;
use owncord_ui::kit::{IconName, spinner};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ButtonKind, Key, RichAction, RichTextView, Text, Theme, UserText};
use owncord_viewmodel::{ConnectionBadge, Popout, local_time, now_unix, parse_rfc3339};

use super::messages::{EMOJI_DECODE, Revealed, follow};
use super::popout::{Frame, popout};
use super::rich::{ChatResolve, physical};
use super::shell::ServerShell;

/// A list of pinned messages being shown.
pub(crate) struct PinsList {
    slot: Slot,
    session: SessionId,
    channel: ChannelId,
    /// `None` until the first read lands.
    rows: Option<Vec<Arc<MessageRow>>>,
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
#[derive(Debug, Clone, Copy)]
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
        self.pins.as_ref().and_then(|p| p.rows.clone())
    }

    /// The pinned messages of the open thread, while their list is open and
    /// read (tests).
    pub fn thread_pins(&self) -> Option<Vec<Arc<MessageRow>>> {
        self.thread_pins.as_ref().and_then(|p| p.rows.clone())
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
            let rows = read.await;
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
        let (rows, revealed) = list
            .take()
            .filter(|p| p.session == session && p.channel == channel)
            .map(|p| (p.rows, p.revealed))
            .unwrap_or_default();
        *list = Some(PinsList {
            slot,
            session,
            channel,
            rows,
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
    let body = cards(shell, list, window.scale_factor(), cx);
    let frame = Frame {
        id: "pins-panel",
        icon: IconName::Pin,
        title: Key::PinsTitle,
        close: Key::PinsClose,
        count: list.rows.as_ref().map(Vec::len),
    };
    Some(popout(shell, frame, body, window, cx))
}

/// The cards of `list`, or the line that stands for them.
fn cards(
    shell: &ServerShell,
    list: &PinsList,
    scale: f32,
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
    };
    match &list.rows {
        Some(rows) if !rows.is_empty() => rows
            .iter()
            .enumerate()
            .map(|(ix, row)| card(shell, list, row, ix, scale, cx))
            .collect(),
        Some(_) => vec![note(Key::PinsEmpty, "pins-empty").into_any_element()],
        None if list.failed => {
            let (me, slot) = (cx.entity().downgrade(), list.slot);
            let retry = Button::new(
                "pins-retry",
                ButtonKind::Secondary,
                Text::new(Key::ThreadsRetry),
            )
            .small()
            .on_click(move |_, cx| {
                drop(me.update(cx, |s, cx| s.retry_pins(slot, cx)));
            });
            vec![
                note(Key::PinsLoadFailed, "pins-failed").into_any_element(),
                div()
                    .debug_selector(|| "pins-retry".into())
                    .flex()
                    .justify_center()
                    .pb(t.space.s2)
                    .child(retry)
                    .into_any_element(),
            ]
        }
        None => vec![
            div()
                .debug_selector(|| "pins-loading".into())
                .flex()
                .justify_center()
                .p(t.space.s4)
                .child(spinner())
                .into_any_element(),
        ],
    }
}

/// The open thread's pinned messages, dropped down under its header over the
/// messages, or `None` while they are closed. A press beside them closes them.
pub(crate) fn thread_pins(
    shell: &ServerShell,
    scale: f32,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let list = shell.thread_pins.as_ref()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let body = cards(shell, list, scale, cx);
    let title = Text::new(Key::ThreadPins).resolve().to_uppercase();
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
                    .max_h(px(440.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(t.space.s3)
                    .flex()
                    .flex_col()
                    .gap(t.space.s2)
                    .rounded(t.radius.md)
                    .bg(c.bg_tertiary)
                    .border_1()
                    .border_color(c.border_strong)
                    .shadow_lg()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.text_muted)
                            .child(title),
                    )
                    .children(body)
                    .with_bar(Bar::List),
            )
            .into_any_element(),
    )
}

fn card(
    shell: &ServerShell,
    list: &PinsList,
    row: &Arc<MessageRow>,
    ix: usize,
    scale: f32,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let m = shell.models.read(cx);
    let (tz, times) = (m.tz().clone(), m.times.read(cx));
    let date = parse_rfc3339(&row.timestamp)
        .and_then(|unix| local_time(unix, &tz))
        .map(|local| times.full_date_time(local))
        .unwrap_or_default();
    let can_unpin = shell.affordances_for(row, cx).pin;
    let index = Rc::clone(&shell.names.borrow());
    let author = super::messages::author_names(row, &index).0;
    let resolve = ChatResolve {
        index: &index,
        tz: &tz,
        times: shell.models.read(cx).times.read(cx),
        now: now_unix(),
        emoji: Some((cx, physical(EMOJI_DECODE, scale))),
        soonest: std::cell::Cell::default(),
    };
    let text = RichTextView::new(
        ElementId::NamedInteger("pin-text".into(), ix as u64),
        &row.rich,
        &row.mentions,
        &resolve,
    );
    let open = (list.revealed.borrow().get(&row.key).cloned()).unwrap_or_default();
    let (key, revealed, rich) = (row.key, Rc::clone(&list.revealed), Arc::clone(&row.rich));
    let (me, models) = (cx.entity().downgrade(), shell.models.clone());
    let text = text
        .revealed(open)
        .on_action(move |action, window, cx| match action {
            RichAction::Spoiler(id) => {
                let mut all = revealed.borrow_mut();
                Rc::make_mut(all.entry(key).or_default()).insert(id);
                window.refresh();
            }
            action => {
                // The lists lie over the place it leads to.
                if matches!(action, RichAction::Message { .. } | RichAction::Channel(_)) {
                    drop(me.update(cx, |s, cx| {
                        s.close_popout(cx);
                        s.close_thread_pins(cx);
                    }));
                }
                follow(&me, &models, &rich, action, window, cx);
            }
        });
    let jump = row.server_id().map(|message| {
        let (me, channel) = (cx.entity().downgrade(), row.channel);
        div()
            .flex_none()
            .debug_selector(move || format!("pin-jump-{ix}"))
            .child(
                Button::new(
                    ElementId::NamedInteger("pin-jump".into(), ix as u64),
                    ButtonKind::Secondary,
                    Text::new(Key::PinsJump),
                )
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |s, cx| s.jump_to_pin(channel, message, cx)));
                }),
            )
    });
    let unpin = can_unpin.then(|| {
        let (me, row) = (cx.entity().downgrade(), Arc::clone(row));
        div()
            .debug_selector(move || format!("pin-unpin-{ix}"))
            .child(
                Button::icon(
                    ElementId::NamedInteger("pin-unpin".into(), ix as u64),
                    IconName::X,
                    Text::new(Key::PinsUnpin),
                )
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |s, cx| s.unpin(&row, cx)));
                }),
            )
    });
    div()
        .debug_selector(move || format!("pin-card-{ix}"))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(t.space.s1)
        .p(t.space.s3)
        .rounded(t.radius.md)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s2)
                .min_w_0()
                .child(Avatar::new(author.clone(), px(24.)).picture(
                    index.author_picture(row, Spot("pin", i64::try_from(ix).unwrap_or(0))),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.space.s1)
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c.header_primary)
                                        .child(UserText::new(author).0),
                                )
                                .children(AuthorTag::of(&row.byline, ("pin-author-tag", ix))),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(date),
                        ),
                )
                .children(jump)
                .children(unpin),
        )
        .child(text)
        .when(row.content.is_empty() && !row.attachments.is_empty(), |d| {
            d.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ReplyAttachment).resolve()),
            )
        })
        .into_any_element()
}
