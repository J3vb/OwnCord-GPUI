//! The DM popup (design UI-12, D-131): a panel (380 x 470 by default, the
//! user can resize it, `super::dm_resize`) above the bottom bar with the conversation's header, the same message list and composer
//! the main pane uses, and the typing line. One popup at a time.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use owncord_client::types::{ChannelId, SavedDraft, SessionId, UserStatus, WindowKey};
use owncord_ui::components::Avatar;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MessageList, MessageListEvent, Text, Theme};
use owncord_viewmodel::autocomplete::apply_picked_mentions;
use owncord_viewmodel::{Draft, DraftKey, now_unix};

use super::composer_ring::ComposerRing;
use super::conversation::{Conversation, ConversationEvent, ConversationParts, NewLine};
use super::direct::DirectDock;
use super::dm_data::chat_line;
use super::messages::{Revealed, RowContext, row_renderer, start_view};
use super::rich::NameIndex;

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
        let Some(open) = self.popup.take() else {
            return;
        };
        open.pane.update(cx, Conversation::leave);
        self.composer.end_composition(window, cx);
        let draft = self.draft(cx);
        self.carried = Draft::default();
        let key = DraftKey {
            session: open.session,
            channel: open.channel,
        };
        let drafts = self.models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.set(key, draft));
        self.composer.set_value("", window, cx);
        self.ring.update(cx, ComposerRing::cleared);
        self.own_typing.put("");
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    pub(super) fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let outgoing = self.outgoing(cx);
        if self.ring.update(cx, |r, cx| r.typed(&outgoing, cx)) {
            cx.notify();
        }
        let text = self.composer.value(cx);
        if self.own_typing.edited(&text)
            && let Some(open) = &self.popup
        {
            let (session, channel) = (open.session, open.channel);
            if !text.is_empty() {
                self.chat.typing(session, channel, cx);
            }
            let draft = self.draft(cx).into();
            self.chat.keep_draft(session, channel, draft, cx);
        }
    }

    /// The composer's text as it goes out: picked mentions as id tokens.
    fn outgoing(&self, cx: &App) -> String {
        apply_picked_mentions(&self.composer.value(cx), &self.carried.picks)
    }

    /// The composer's text, with the mentions and the reply it had in the
    /// main chat.
    fn draft(&self, cx: &App) -> Draft {
        Draft {
            text: self.composer.value(cx).to_string(),
            ..self.carried.clone()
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
        let line = NewLine::default();
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            line: Rc::clone(&line),
            clock: super::rich::RelativeClock::default(),
            session,
            window: entity.clone(),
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
        let pane = {
            let parts = ConversationParts {
                models: self.models.clone(),
                chat: Rc::clone(&self.chat),
                session,
                channel,
                list: list.clone(),
                line,
                places: Rc::clone(&self.places),
                names: Rc::clone(&self.names),
                today: Rc::clone(&self.today),
            };
            cx.new(|cx| Conversation::new(parts, cx))
        };
        let reading = cx.subscribe(&pane, |this, _, ev, cx| {
            let ConversationEvent::Reading(on) = ev;
            this.set_dm_at_bottom(*on, cx);
        });
        self.set_dm_at_bottom(pane.read(cx).reading(), cx);
        self.popup = Some(PopupWindow {
            session,
            channel,
            list,
            pane,
            _reading: reading,
            _events: events,
            _media: media,
        });
        let drafts = self.models.read(cx).drafts.clone();
        let draft = drafts.update(cx, |d, _| d.take(DraftKey { session, channel }));
        if !draft.text.is_empty() {
            self.composer.insert(&draft.text, window, cx);
            self.own_typing.put(&draft.text);
            self.carried = Draft {
                text: String::new(),
                ..draft
            };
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
            MessageListEvent::NeedOlder => self.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => self.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => self.chat.release_history(session, w, cx),
            // Jumps open in the main pane; the conversation's own view
            // follows the rest.
            _ => {}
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
        let target = self.popup.as_ref().map(|p| (p.session, p.channel));
        let reason = self.posting.refresh(
            &self.models,
            target,
            &self.composer,
            Self::update_placeholder,
            window,
            cx,
        );
        if let Some(reason) = reason {
            self.composer.set_placeholder(reason, window, cx);
            return;
        }
        let Some((session, channel)) = target else {
            return;
        };
        let text = super::dm_data::dm_placeholder(&self.models, session, channel, cx);
        self.composer.set_placeholder(text, window, cx);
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
        if self.posting.locked() {
            return;
        }
        let (session, channel) = (open.session, open.channel);
        let text = self.outgoing(cx);
        if text.trim().is_empty() {
            return;
        }
        if !self.ring.update(cx, |r, cx| r.may_send(&text, cx)) {
            cx.notify();
            return;
        }
        let sent = self.chat.send_message(session, channel, text, cx);
        if let Err(why) = sent {
            self.ring.update(cx, |r, cx| r.refuse(why, cx));
            cx.notify();
        } else {
            if let Some(p) = &self.popup {
                p.pane.clone().update(cx, Conversation::show_sent);
            }
            self.composer.set_value("", window, cx);
            self.ring.update(cx, ComposerRing::cleared);
            self.own_typing.put("");
            self.carried = Draft::default();
            self.chat
                .keep_draft(session, channel, SavedDraft::default(), cx);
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
                        .child(open.pane.clone()),
                )
                .child(self.typing.clone())
                .child(
                    div()
                        .debug_selector(|| "dm-composer".into())
                        .flex_none()
                        .px(t.space.s3)
                        .pb(t.space.s3)
                        .children(self.posting.line(&self.composer, cx))
                        .children(self.ring.read(cx).bar(&self.ring, cx))
                        .child(self.composer.render_with(
                            "dm-composer".into(),
                            self.ring.clone().into_any_element(),
                        )),
                )
                .children(self.resize_handles(window, cx))
                .into_any_element(),
        )
    }
}
