//! The DM popup (design UI-12, D-131): a panel (380 x 470 by default, the
//! user can resize it, `super::dm_resize`) above the bottom bar with the conversation's header, the same message list and composer
//! the main pane uses, and the typing line. One popup at a time.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Styled as _, Subscription, Window, div, px,
};
use owncord_client::types::{ChannelId, SessionId, WindowKey};
use owncord_ui::kit::IconName;
use owncord_ui::message_row::RowLook;
use owncord_ui::{Button, Key, MessageList, MessageListEvent, Text, Theme};
use owncord_viewmodel::DraftKey;

use super::conversation::{Conversation, ConversationEvent, ConversationParts, NewLine};
use super::direct::DirectDock;
use super::dm_heading::DmHeading;
use super::message_box::MessageBox;
use super::messages::{Revealed, RowContext, row_renderer, start_view};
use super::opened_focus::focus_opened;

/// The open conversation of the popup.
pub(crate) struct PopupWindow {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) list: Entity<MessageList>,
    pub(crate) pane: Entity<Conversation>,
    _reading: Subscription,
    _events: Subscription,
    _media: Vec<Subscription>,
}

/// A button of the popup's header.
fn header_tool(
    id: &'static str,
    glyph: IconName,
    label: Key,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let button = Button::tool(id, glyph, Text::new(label), (28., 16.), cx).on_click(on_click);
    div().debug_selector(move || id.into()).child(button)
}

impl DirectDock {
    /// Follows the navigator: shows the popup's conversation, or drops it
    /// when the popup minimised, closed or has no room.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let target = nav
            .session()
            .zip(nav.open_dm())
            .filter(|_| !Self::narrow(window));
        if target != self.popup.as_ref().map(|p| (p.session, p.channel)) {
            self.show_popup(target, window, cx);
        } else if let Some(p) = &self.popup {
            // The navigator may have left and come back since.
            let reading = p.pane.read(cx).reading();
            self.set_dm_at_bottom(reading, cx);
        }
        self.update_placeholder(window, cx);
        cx.notify();
    }

    /// Parks the composer's text as the draft of the conversation it was
    /// typed in.
    pub(super) fn park_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A drag of a handle ends with its popup: the button may come up
        // where no listener sees it any more.
        self.drag = None;
        self.live_size = None;
        if let Some(open) = &self.popup {
            open.pane.clone().update(cx, |c, cx| c.leave(cx));
        }
        self.message_box.update(cx, |b, cx| b.park(window, cx));
        self.own_typing.put("");
        if let Some(open) = self.popup.take() {
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                drop(shell.update(cx, |s, cx| s.drop_edit_in(open.channel, cx)));
            });
        }
        self.tray.update(cx, |t, cx| t.show(None, window, cx));
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    pub(super) fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if self.message_box.read(cx).restored(&text) {
            self.own_typing.put(&text);
        }
        if self.own_typing.edited(&text)
            && let Some(open) = &self.popup
        {
            let (session, channel) = (open.session, open.channel);
            if !text.is_empty() {
                self.chat.typing(session, channel, cx);
            }
            self.message_box.update(cx, |b, cx| b.keep_draft(cx));
        }
    }

    fn show_popup(
        &mut self,
        target: Option<(SessionId, ChannelId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_focus = self.popup_focus.contains_focused(window, cx);
        self.park_draft(window, cx);
        let Some((session, channel)) = target else {
            if had_focus {
                // The popup folded with the focus in it: the main
                // composer takes it back.
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    shell.update(cx, |s, cx| s.focus_composer(window, cx)).ok();
                });
            }
            return;
        };
        let entity = self
            .models
            .update(cx, |m, cx| m.window(WindowKey(channel), cx));
        let line = NewLine::default();
        let look: Rc<Cell<RowLook>> = Rc::default();
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            line: Rc::clone(&line),
            clock: super::rich::RelativeClock::default(),
            session,
            look: Rc::clone(&look),
            quotes: Default::default(),
            plans: Default::default(),
            window: entity.clone(),
            pressed_link: Rc::default(),
        });
        let padding = Theme::of(cx).space.s3;
        let models = self.models.clone();
        let list = cx.new(|cx| {
            let mut l = MessageList::new(entity.clone(), render_row, cx);
            l.follow_density(look, false, cx);
            l.set_bottom_padding(padding, cx);
            l.set_start_view(Rc::new(start_view(models, channel)), cx);
            l
        });
        let events = cx.subscribe(&list, move |this, _, ev: &MessageListEvent, cx| {
            this.on_list(session, channel, *ev, cx);
        });
        // A picture that finished loading, a download's progress or a
        // playing clip redraws the rows on screen.
        let redraw = list.downgrade();
        // The server refused a DM, or took one again.
        let mut media = vec![cx.observe_in(&entity, window, |this, _, window, cx| {
            let target = this.popup.as_ref().map(|o| (o.session, o.channel));
            if this.posting.moved(&this.models, target, cx) {
                this.update_placeholder(window, cx);
                cx.notify();
            }
        })];
        if let Some(tick) = owncord_services::Pictures::tick(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&tick, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(jobs) = owncord_services::Downloads::jobs(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&jobs, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        media.extend(owncord_services::Clips::follow_rows(
            &list,
            (session, channel),
            cx,
        ));
        let pane = {
            let parts = ConversationParts {
                models: self.models.clone(),
                chat: Rc::clone(&self.chat),
                session,
                channel,
                list: list.clone(),
                line,
                names: Rc::clone(&self.names),
                today: Rc::clone(&self.today),
                shell: self.shell.clone(),
            };
            cx.new(|cx| Conversation::new(parts, cx))
        };
        let reading = cx.subscribe(&pane, |this, _, ev, cx| {
            let ConversationEvent::Reading(on) = ev;
            this.set_dm_at_bottom(*on, cx);
        });
        self.set_dm_at_bottom(pane.read(cx).reading(), cx);
        media.extend(owncord_services::uploads::follow_rows(&list, cx));
        let reply = super::cached::follow_reply(&self.message_box, list.entity_id(), cx);
        media.push(reply);
        self.popup = Some(PopupWindow {
            session,
            channel,
            list,
            pane,
            _reading: reading,
            _events: events,
            _media: media,
        });
        let key = DraftKey { session, channel };
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        let draft = (self.message_box).update(cx, |b, cx| b.enter(session, channel, window, cx));
        self.own_typing.put(&draft);
        focus_opened(&self.tray, &self.models, &self.overlay, window, cx);
    }

    /// Turns the list's paging asks into client commands, and keeps the
    /// navigator's read-state flag.
    fn on_list(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        ev: MessageListEvent,
        cx: &mut Context<Self>,
    ) {
        let w = WindowKey(channel);
        match ev {
            MessageListEvent::NeedOlder => self.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => self.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => self.chat.release_history(session, w, cx),
            MessageListEvent::Jumped { message, landing } => {
                let done = self
                    .shell
                    .update(cx, |s, cx| s.jumped(channel, message, landing, cx));
                drop(done);
            }
            // The conversation's own view follows the rest.
            _ => {}
        }
    }

    fn set_dm_at_bottom(&self, at: bool, cx: &mut Context<Self>) {
        self.nav_update(cx, |n| n.set_dm_at_bottom(at));
    }

    /// Measures the popup's rows again when a name they may show changed, and
    /// looks at the name in the message box.
    pub(super) fn names_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.places_moved(cx);
        self.update_placeholder(window, cx);
        cx.notify();
    }

    /// The same where nothing else of the popup can have changed.
    pub(super) fn places_moved(&mut self, cx: &mut Context<Self>) {
        if self.names_seen.moved(self.models.read(cx), cx) {
            self.remeasure(cx);
        }
    }

    /// Measures the popup's rows again: a timestamp in a message got another
    /// length, or a name did.
    pub(super) fn remeasure(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.popup {
            p.list.update(cx, MessageList::remeasure_all);
        }
        cx.notify();
    }

    /// "Message @name" for the popup's conversation.
    pub(super) fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.popup.as_ref().map(|p| (p.session, p.channel));
        let was_locked = self.posting.locked();
        let moved = self.posting.moved(&self.models, target, cx);
        let reason = self.posting.refresh(
            &self.models,
            target,
            &self.composer,
            Self::update_placeholder,
            window,
            cx,
        );
        // What the messages take, such as a reaction, changes with it.
        if let Some(open) = self.popup.as_ref().filter(|_| moved) {
            open.list.update(cx, |_, cx| cx.notify());
        }
        if let Some(reason) = reason {
            if !was_locked {
                self.message_box.update(cx, MessageBox::close_list);
            }
            self.tray
                .update(cx, |t, cx| t.set_placeholder(reason, window, cx));
            return;
        }
        let Some((session, channel)) = target else {
            return;
        };
        let text = super::dm_data::dm_placeholder(&self.models, session, channel, cx);
        self.tray
            .update(cx, |t, cx| t.set_placeholder(text, window, cx));
    }

    /// Sends the composer's text (Enter), as the main pane does.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.posting.locked() {
            return;
        }
        let tray = self.tray.clone();
        if (self.message_box).update(cx, |b, cx| b.send(&tray, window, cx)) {
            if let Some(p) = &self.popup {
                p.pane.clone().update(cx, Conversation::show_sent);
            }
            self.own_typing.put("");
        }
    }

    /// The popup, `right` px from the dock's right edge and `bottom` px
    /// above its bottom edge; `None` when none is open.
    pub(super) fn popup(
        &self,
        right: f32,
        bottom: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.popup.as_ref()?;
        let size = self.popup_size_now(cx);
        let t = *Theme::of(cx);
        let c = t.colors;
        let heading = DmHeading::of(
            self.models.read(cx),
            open.session,
            open.channel,
            &self.names.borrow(),
            cx,
        )
        .map(|h| {
            (
                h.is_group(),
                h.compact("dm-popup-title", self.shell.clone(), cx),
            )
        });
        let group = heading.as_ref().is_some_and(|(group, _)| *group);
        let call = (!group).then(|| {
            super::call_panel::call_header_button(
                "dm-popup-call",
                &self.models,
                &self.chat,
                (open.session, open.channel),
                16.,
                cx,
            )
        });
        let (main, min, close) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        Some(
            div()
                .id("dm-popup")
                .debug_selector(|| "dm-popup".into())
                .track_focus(&self.popup_focus)
                .occlude()
                .absolute()
                .bottom(bottom)
                .right(px(right))
                .w(px(size.w))
                .h(px(size.h))
                .flex()
                .flex_col()
                .rounded(t.radius.lg)
                .bg(c.bg_primary)
                .border_1()
                .child(owncord_ui::toast::beside_here())
                .border_color(c.border)
                .shadow_lg()
                .overflow_hidden()
                .on_mouse_down_out(cx.listener(|this, ev, window, cx| {
                    this.press_outside_popup(ev, window, cx);
                }))
                .child(
                    div()
                        .debug_selector(|| "dm-popup-header".into())
                        .flex_none()
                        .py(px(6.))
                        .pl(px(10.))
                        .pr(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .border_b_1()
                        .border_color(c.border)
                        .bg(c.bg_secondary)
                        .children(heading.map(|(_, heading)| heading))
                        .children(call)
                        .child(header_tool(
                            "dm-popup-main",
                            IconName::Maximize,
                            Key::DmOpenMain,
                            move |window, cx| {
                                main.update(cx, |d, cx| d.move_to_main(window, cx)).ok();
                            },
                            cx,
                        ))
                        .child(header_tool(
                            "dm-popup-minimise",
                            IconName::ChevronDown,
                            Key::DmMinimise,
                            move |_, cx| {
                                min.update(cx, |d, cx| d.minimise(cx)).ok();
                            },
                            cx,
                        ))
                        .child(header_tool(
                            "dm-popup-close",
                            IconName::X,
                            Key::Close,
                            move |_, cx| {
                                close.update(cx, |d, cx| d.close_popup(cx)).ok();
                            },
                            cx,
                        )),
                )
                .child(self.call.clone())
                .child(
                    div()
                        .debug_selector(|| "dm-popup-messages".into())
                        .flex_1()
                        .min_h_0()
                        .child(open.pane.clone()),
                )
                .child(self.waiting_notice.clone())
                .child(self.typing.clone())
                .child(
                    div()
                        .debug_selector(|| "dm-composer".into())
                        .flex_none()
                        .px(t.space.s3)
                        .pb(t.space.s3)
                        .child(self.message_box.clone())
                        .children(self.posting.line(&self.composer, cx))
                        .child(self.tray.clone())
                        .children(super::message_pick::hint(&self.message_box, cx)),
                )
                .child(self.tray.read(cx).zone())
                .children(self.resize_handles(window, cx))
                .into_any_element(),
        )
    }
}
