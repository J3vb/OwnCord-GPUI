//! The DM popup (design UI-12, D-131): a panel (380 x 470 by default, the
//! user can resize it, `super::dm_resize`) above the bottom bar with the conversation's header, the same message list and composer
//! the main pane uses, and the typing line. One popup at a time.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Styled as _, Subscription, Window, div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MessageList, Text, Theme};

use super::call_panel::{HeaderCall, call_header_button};
use super::conversation::{Conversation, ConversationEvent, ConversationParts};
use super::direct::DirectDock;
use super::dm_heading::DmHeading;
use super::upload_tray::Pane;

/// The open conversation of the popup.
pub(crate) struct PopupWindow {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) list: Entity<MessageList>,
    pub(crate) pane: Entity<Conversation>,
    _reading: Subscription,
    _reply: Subscription,
    _refused: Subscription,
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
            .filter(|_| !Self::narrow(window, cx));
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
        let old = self.popup.take();
        self.input.leave(old.as_ref().map(|p| &p.pane), window, cx);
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
        let pane = {
            let parts = ConversationParts {
                models: self.models.clone(),
                chat: Rc::clone(&self.chat),
                session,
                channel,
                pane: Pane::Dm,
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
        let list = pane.read(cx).list().clone();
        let reply = super::cached::follow_reply(&self.input.message_box, list.entity_id(), cx);
        // The server refused a DM, or took one again.
        let rows = list.read(cx).window().clone();
        let refused = cx.observe_in(&rows, window, |this, _, window, cx| {
            if this.input.lock_moved(cx) {
                this.update_placeholder(window, cx);
                cx.notify();
            }
        });
        self.popup = Some(PopupWindow {
            session,
            channel,
            list,
            pane,
            _reading: reading,
            _reply: reply,
            _refused: refused,
        });
        self.input.enter(session, channel, window, cx);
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
        let pane = self.popup.as_ref().map(|p| &p.pane);
        if (self.input).lock(pane, Self::update_placeholder, window, cx) {
            return;
        }
        let Some((session, channel)) = self.popup.as_ref().map(|p| (p.session, p.channel)) else {
            return;
        };
        let text = super::dm_data::dm_placeholder(&self.models, session, channel, cx);
        self.input.set_placeholder(text, window, cx);
    }

    /// Sends the composer's text (Enter), as the main pane does.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.popup.as_ref().map(|p| &p.pane);
        self.input.send(pane, window, cx);
    }

    /// The popup's top row: who it is with and its buttons.
    fn popup_header(&self, open: &PopupWindow, cx: &mut Context<Self>) -> Div {
        let c = Theme::of(cx).colors;
        let heading = DmHeading::of(
            self.models.read(cx),
            open.session,
            open.channel,
            &self.names.borrow(),
            cx,
        )
        .map(|h| {
            let group = h.is_group();
            (group, h.compact("dm-popup-title", self.shell.clone(), cx))
        });
        let group = heading.as_ref().is_some_and(|(group, _)| *group);
        let call = (!group).then(|| {
            let dm = (open.session, open.channel);
            call_header_button(HeaderCall::Popup, &self.models, &self.chat, dm, cx)
        });
        let (main, min, close) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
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
            ))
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
        self.call.read(cx).set_popup_height(size.h);
        let t = *Theme::of(cx);
        let c = t.colors;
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
                .child(self.popup_header(open, cx))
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
                        .child(self.input.message_box.clone())
                        .children(self.input.posting.line(&self.input.composer, cx))
                        .child(self.input.tray.clone())
                        .children(super::message_pick::hint(&self.input.message_box, cx)),
                )
                .child(self.input.tray.read(cx).zone())
                .children(self.resize_handles(window, cx))
                .into_any_element(),
        )
    }
}
