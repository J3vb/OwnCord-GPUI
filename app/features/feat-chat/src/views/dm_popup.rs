//! The DM popup (design UI-12, D-131): a panel (380 x 470 by default, the
//! user can resize it, `super::dm_resize`) above the bottom bar with the conversation's header, the same message list and composer
//! the main pane uses, and the typing line. One popup at a time.

use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, Subscription, Window, div, px,
};
use owncord_client::types::{ChannelId, SessionId, UserStatus, WindowKey, message_too_long};
use owncord_ui::components::Avatar;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MessageList, MessageListEvent, Text, Theme};
use owncord_viewmodel::{DraftKey, now_unix};

use super::direct::DirectDock;
use super::dm_data::{chat_line, dm_title};
use super::messages::{Revealed, RowContext, row_renderer, start_view};
use super::rich::NameIndex;

/// The open conversation of the popup.
pub(crate) struct PopupWindow {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) list: Entity<MessageList>,
    _events: Subscription,
    _media: Vec<Subscription>,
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
        let Some(open) = self.popup.take() else {
            return;
        };
        self.composer.end_composition(window, cx);
        let text = self.composer.value(cx).to_string();
        let key = DraftKey {
            session: open.session,
            channel: open.channel,
        };
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.set(key, text));
        self.composer.set_value("", window, cx);
        self.own_typing.put("");
    }

    /// Tells the others the viewer types in the DM, when a change of the
    /// composer's text is theirs.
    pub(super) fn tell_typing(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if self.own_typing.typed(&text)
            && let Some(open) = &self.popup
        {
            self.chat.typing(open.session, open.channel, cx);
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
        self.names_fp = NameIndex::fingerprint(self.models.read(cx), cx);
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            session,
            window: entity.clone(),
            pressed_link: Rc::default(),
        });
        let padding = Theme::of(cx).space.s3;
        let models = self.models.clone();
        let list = cx.new(|cx| {
            let mut l = MessageList::new(entity.clone(), render_row, cx);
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
        let mut media = Vec::new();
        if let Some(tick) = crate::Pictures::tick(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&tick, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(jobs) = crate::Downloads::jobs(cx) {
            let redraw = redraw.clone();
            media.push(cx.observe(&jobs, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        if let Some(player) = crate::Clips::player(cx) {
            media.push(cx.observe(&player, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }));
        }
        // A new list opens at the live edge.
        self.set_dm_at_bottom(true, cx);
        self.popup = Some(PopupWindow {
            session,
            channel,
            list,
            _events: events,
            _media: media,
        });
        let drafts = self.models.read(cx).drafts.clone();
        let draft = drafts.update(cx, |d, _| d.take(DraftKey { session, channel }));
        if !draft.is_empty() {
            self.composer.insert(&draft, window, cx);
            self.own_typing.put(&draft);
        }
        self.composer.focus(window, cx);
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
            MessageListEvent::AtBottom(at) => self.set_dm_at_bottom(at, cx),
            MessageListEvent::NeedOlder => self.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => self.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => self.chat.release_history(session, w, cx),
            MessageListEvent::Jumped { message, found } => {
                let done = self
                    .shell
                    .update(cx, |s, cx| s.jumped(channel, message, found, cx));
                drop(done);
            }
        }
    }

    fn set_dm_at_bottom(&self, at: bool, cx: &mut Context<Self>) {
        self.nav_update(cx, |n| n.set_dm_at_bottom(at));
    }

    /// Measures the popup's rows again when a name they may show changed.
    pub(super) fn names_moved(&mut self, cx: &mut Context<Self>) {
        let fp = NameIndex::fingerprint(self.models.read(cx), cx);
        if fp != self.names_fp {
            self.names_fp = fp;
            if let Some(p) = &self.popup {
                p.list.update(cx, MessageList::remeasure_all);
            }
        }
        cx.notify();
    }

    /// "Message @name" for the popup's conversation.
    pub(super) fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session, channel)) = self.popup.as_ref().map(|p| (p.session, p.channel)) else {
            return;
        };
        let name = dm_title(self.models.read(cx), session, channel, cx).unwrap_or_default();
        self.composer.set_placeholder(
            Text::new(Key::ComposerPlaceholderDm).arg("name", name),
            window,
            cx,
        );
    }

    /// Sends the composer's text (Enter), as the main pane does.
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.is_composing(cx) {
            self.composer.end_composition(window, cx);
            return;
        }
        let Some(open) = self.popup.as_ref() else {
            return;
        };
        let (session, channel) = (open.session, open.channel);
        let typed = self.composer.value(cx);
        let text = self.models.read(cx).with_emoji(session, &typed);
        if text.trim().is_empty() || message_too_long(&text) {
            return;
        }
        if self.chat.send_message(session, channel, text, cx).is_ok() {
            self.composer.set_value("", window, cx);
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
        let m = self.models.read(cx);
        let line = m
            .direct
            .read(cx)
            .entry(open.session, open.channel)
            .map(|e| chat_line(m, open.session, e, now_unix(), cx));
        let (title, avatar, status) = line.map_or_else(
            || {
                (
                    SharedString::default(),
                    SharedString::default(),
                    UserStatus::Offline,
                )
            },
            |l| (l.title, l.avatar_name, l.status),
        );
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
                .border_color(c.border)
                .shadow_lg()
                .overflow_hidden()
                .on_mouse_down_out(cx.listener(|this, ev, _, cx| this.press_outside_popup(ev, cx)))
                .child(
                    div()
                        .debug_selector(|| "dm-popup-header".into())
                        .flex_none()
                        .h(t.layout.header_height)
                        .px(t.space.s3)
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .border_b_1()
                        .border_color(c.border)
                        .child(Avatar::new(avatar, px(32.)).status(status, c.bg_primary))
                        .child(
                            div()
                                .debug_selector(|| "dm-popup-title".into())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(t.text.lg)
                                .font_weight(FontWeight::BOLD)
                                .text_color(c.header_primary)
                                .child(title),
                        )
                        .child(
                            div().debug_selector(|| "dm-popup-main".into()).child(
                                Button::icon(
                                    "dm-popup-main",
                                    IconName::Maximize,
                                    Text::new(Key::DmOpenMain),
                                )
                                .on_click(move |window, cx| {
                                    main.update(cx, |d, cx| d.move_to_main(window, cx)).ok();
                                }),
                            ),
                        )
                        .child(
                            div().debug_selector(|| "dm-popup-minimise".into()).child(
                                Button::icon(
                                    "dm-popup-minimise",
                                    IconName::Minus,
                                    Text::new(Key::DmMinimise),
                                )
                                .on_click(move |_, cx| {
                                    min.update(cx, |d, cx| d.minimise(cx)).ok();
                                }),
                            ),
                        )
                        .child(
                            div().debug_selector(|| "dm-popup-close".into()).child(
                                Button::icon("dm-popup-close", IconName::X, Text::new(Key::Close))
                                    .on_click(move |_, cx| {
                                        close.update(cx, |d, cx| d.close_popup(cx)).ok();
                                    }),
                            ),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "dm-popup-messages".into())
                        .flex_1()
                        .min_h_0()
                        .child(open.list.clone()),
                )
                .child(self.typing.clone())
                .child(
                    div()
                        .debug_selector(|| "dm-composer".into())
                        .flex_none()
                        .px(t.space.s3)
                        .pb(t.space.s3)
                        .child(self.composer.render_with(
                            "dm-composer".into(),
                            vec![super::reaction_picker::emoji_button(
                                &self.shell,
                                &self.composer,
                                open.session,
                                "dm-emoji-button",
                            )],
                        )),
                )
                .children(self.resize_handles(window, cx))
                .into_any_element(),
        )
    }
}
