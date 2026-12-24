//! What a moderator can do to somebody in a voice channel, as lines at the
//! foot of that person's menu (UI-64): mute or deafen them for everybody,
//! move them to another channel, take them out.
//!
//! The lines follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/channels/sidebar/volumeMenu.ts`
//! (`appendModerationSection`).

use owncord_ui::dialog::popup;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DismissEvent, Entity, EventEmitter, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, Render, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, canvas, deferred,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{CallAction, ChannelId, SessionId, UserId, VoiceStateRow};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::{ConnectionBadge, ModerationState, ViewModels, VoiceModeration};

use crate::ChatActions;

/// One of the lines that need no channel to pick, which the menu of a person
/// has too.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VoiceAct {
    Mute,
    Deafen,
    Disconnect,
}

impl VoiceAct {
    /// Its icon and words for somebody who is as `now` says.
    pub(super) fn face(self, now: ModerationState) -> (IconName, Key) {
        match self {
            Self::Mute if now.muted => (IconName::Mic, Key::ModeratorUnmute),
            Self::Mute => (IconName::MicOff, Key::ModeratorMute),
            Self::Deafen if now.deafened => (IconName::Headphones, Key::ModeratorUndeafen),
            Self::Deafen => (IconName::HeadphoneOff, Key::ModeratorDeafen),
            Self::Disconnect => (IconName::PhoneOff, Key::ModeratorDisconnect),
        }
    }

    /// What it does to `user` in `channel`, who was as `now` says when it
    /// was drawn.
    pub(super) fn action(
        self,
        channel: ChannelId,
        user: UserId,
        now: ModerationState,
    ) -> CallAction {
        match self {
            Self::Mute => CallAction::Mute {
                channel,
                user,
                muted: !now.muted,
            },
            Self::Deafen => CallAction::Deafen {
                channel,
                user,
                deafened: !now.deafened,
            },
            Self::Disconnect => CallAction::Disconnect { user },
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Mute => "moderator-mute",
            Self::Deafen => "moderator-deafen",
            Self::Disconnect => "moderator-disconnect",
        }
    }
}

/// Where `user` is and what may be done to them now.
pub(super) fn offer(
    m: &ViewModels,
    session: SessionId,
    user: UserId,
    cx: &App,
) -> Option<(VoiceStateRow, VoiceModeration)> {
    if m.shown_tree().read(cx).session() != Some(session) {
        return None;
    }
    let row = m.voice_row(session, user)?.clone();
    let offer = m.voice_moderation(user, cx);
    (!offer.is_empty()).then_some((row, offer))
}

/// Why nothing can be done on `session` now.
pub(super) fn away(m: &ViewModels, session: SessionId, cx: &App) -> Option<Key> {
    match m.servers.read(cx).entry(session).map(|e| e.badge) {
        Some(ConnectionBadge::Connected) => None,
        Some(ConnectionBadge::Reconnecting | ConnectionBadge::Connecting) => {
            Some(Key::ModeratorReconnecting)
        }
        _ => Some(Key::ModeratorNotConnected),
    }
}

/// The lines; nothing for somebody the user may not touch. Emits
/// [`DismissEvent`] once one was picked.
pub struct ModeratorLines {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    session: SessionId,
    user: UserId,
    /// The list of channels to move them to is open.
    moving: bool,
    /// Where that list was drawn.
    list: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<DismissEvent> for ModeratorLines {}

impl ModeratorLines {
    /// The lines for `user`, who is in voice on `session`.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        session: SessionId,
        user: UserId,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (tree, servers) = (m.shown_tree().clone(), m.servers.clone());
        Self {
            chat,
            session,
            user,
            moving: false,
            list: Rc::default(),
            _subscriptions: [
                cx.observe(&tree, |_, _, cx| cx.notify()),
                cx.observe(&servers, |_, _, cx| cx.notify()),
            ],
            models,
        }
    }

    /// Whether `at` is on the open list of channels, which stands beside
    /// the menu: a press there is not a click away from it.
    pub fn covers(&self, at: Point<Pixels>) -> bool {
        self.moving && self.list.get().contains(&at)
    }

    fn offer(&self, cx: &App) -> Option<(VoiceStateRow, VoiceModeration)> {
        offer(self.models.read(cx), self.session, self.user, cx)
    }

    fn away(&self, cx: &App) -> Option<Key> {
        away(self.models.read(cx), self.session, cx)
    }

    /// Does `action` if it is still offered, and closes the menu.
    fn pick(
        &mut self,
        action: impl FnOnce(&VoiceStateRow, &VoiceModeration) -> Option<CallAction>,
        cx: &mut Context<Self>,
    ) {
        if self.away(cx).is_some() {
            return;
        }
        if let Some(action) = (self.offer(cx)).and_then(|(row, offer)| action(&row, &offer)) {
            self.chat.voice_action(self.session, action, cx);
        }
        cx.emit(DismissEvent);
    }

    fn line(
        &self,
        id: &'static str,
        glyph: IconName,
        label: Key,
        color: Hsla,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let t = Theme::of(cx);
        let hover = t.colors.bg_hover;
        let away = self.away(cx).is_some();
        let faint = t.colors.text_faint;
        let list = id == "moderator-move";
        let line = div().id(id);
        let line = if away {
            line
        } else {
            owncord_ui::pressable(line, cx)
        };
        line.debug_selector(move || id.into())
            .px(t.space.s2)
            .py(px(6.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .text_color(if away { faint } else { color })
            .child(
                icon(glyph)
                    .size(px(16.))
                    .flex_none()
                    .when(!away && color == t.colors.text_normal, |i| {
                        i.text_color(t.colors.text_muted)
                    }),
            )
            .child(div().flex_1().child(Text::new(label).resolve()))
            .when(!away, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    // The list closes over the other lines, and stays while
                    // the pointer crosses to it.
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if *on && this.moving != list {
                            this.moving = list;
                            cx.notify();
                        }
                    }))
            })
    }

    /// The line that does `act`.
    fn act(
        &self,
        act: VoiceAct,
        now: ModerationState,
        color: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let user = self.user;
        let (glyph, label) = act.face(now);
        (self.line(act.id(), glyph, label, color, cx)).on_click(cx.listener(
            move |this, _, _, cx| {
                this.pick(
                    |row, offer| {
                        offer.controls?;
                        Some(act.action(row.channel_id, user, now))
                    },
                    cx,
                );
            },
        ))
    }

    fn channels(
        &self,
        to: &[(ChannelId, std::sync::Arc<str>)],
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tree = self.models.read(cx).shown_tree().read(cx);
        let rows: Vec<_> = (to.iter())
            .map(|(id, name)| {
                let id = *id;
                let afk = tree.channel(id).is_some_and(|c| c.voice.afk);
                let name = UserText::new(name.to_string()).0;
                owncord_ui::pressable(div().id(("moderator-to", id.get().unsigned_abs())), cx)
                    .debug_selector(move || format!("moderator-to-{}", id.get()))
                    .px(t.space.s2)
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .child(
                        icon(if afk {
                            IconName::Moon
                        } else {
                            IconName::Volume2
                        })
                        .size(px(16.))
                        .flex_none()
                        .text_color(c.text_muted),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let user = this.user;
                        this.pick(
                            |_, offer| {
                                (offer.move_to.iter().any(|(c, _)| *c == id))
                                    .then_some(CallAction::Move { user, to: id })
                            },
                            cx,
                        );
                    }))
            })
            .collect();
        let bounds = Rc::clone(&self.list);
        let list = popup(&t)
            .id("moderator-channels")
            .debug_selector(|| "moderator-channels".into())
            .w(px(190.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .p(t.space.s1)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .children(rows)
            .with_bar(Bar::List);
        let measured = div().relative().child(list).child(
            canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {})
                .absolute()
                .size_full()
                .inset_0(),
        );
        div()
            .absolute()
            .top_0()
            .right(px(4.))
            .child(deferred(anchored().snap_to_window().child(measured)).with_priority(2))
    }
}

impl Render for ModeratorLines {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let away = self.away(cx);
        if away.is_some() {
            self.moving = false;
        }
        let Some((_, offer)) = self.offer(cx) else {
            return div();
        };
        let mut lines = div()
            .debug_selector(|| "moderator-lines".into())
            .child(div().my(t.space.s1).h(px(1.)).bg(c.border))
            .child(
                div()
                    .px(t.space.s2)
                    .pt(t.space.s1)
                    .pb(px(2.))
                    .text_size(t.text.xs)
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(c.text_faint)
                    .child(Text::new(Key::ModeratorHeading).resolve().to_uppercase()),
            )
            .when_some(away, |d, why| {
                d.child(
                    div()
                        .debug_selector(|| "moderator-away".into())
                        .px(t.space.s2)
                        .pb(t.space.s1)
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(why).resolve()),
                )
            });
        if let Some(now) = offer.controls {
            lines = lines
                .child(self.act(VoiceAct::Mute, now, c.text_normal, cx))
                .child(self.act(VoiceAct::Deafen, now, c.text_normal, cx));
        }
        if !offer.move_to.is_empty() {
            let glyph = IconName::ArrowRight;
            lines = lines.child(
                div()
                    .relative()
                    .child(
                        self.line(
                            "moderator-move",
                            glyph,
                            Key::ModeratorMoveTo,
                            c.text_normal,
                            cx,
                        )
                        .when(self.moving, |d| d.bg(c.bg_hover))
                        .child(icon(IconName::ChevronRight).size(px(14.)))
                        .when(away.is_none(), |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.moving = true;
                                cx.notify();
                            }))
                        }),
                    )
                    .when(self.moving, |d| d.child(self.channels(&offer.move_to, cx))),
            );
        }
        if let Some(now) = offer.controls {
            lines = lines.child(self.act(VoiceAct::Disconnect, now, c.text_danger, cx));
        }
        lines
    }
}
