//! The card of a DM call that rings (UI-62): who calls, how long it still
//! rings, Accept and Decline, in the corner above the Direct button. It is
//! drawn over every screen, also for a server that is not on screen, and
//! while the ringing DM shows its own call panel it stays away.
//!
//! What it says and when it answers follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/IncomingCallBanner.ts` and
//! `acceptRing` in `Client/src/features/direct-messages/dmCalls.ts`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Context, Entity, FontWeight, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, SharedString, Styled as _, Subscription, Task,
    Window, deferred, div, px,
};
use owncord_client::types::{ChannelId, IncomingCall, SessionId, UserStatus};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::AvatarPicture;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::{ConnectionBadge, RouteKind, ViewModels};

use super::call_panel::panel_shows;
use super::call_server::CallServer;
use super::dm_bar::probe;
use super::dm_data::peer_status;
use crate::ChatActions;

/// The card's width.
const CARD_W: f32 = 320.;
/// How long a call rings (`RING_TIMEOUT_MS` of `lib/voice/callRing.ts`).
const RING: Duration = Duration::from_secs(30);
/// How often the time left is drawn again.
const TICK: Duration = Duration::from_millis(500);

/// The corner the card shares with the dock's popup and panel.
#[derive(Default)]
struct Corner {
    /// How far from the dock's right edge the DM popup or the Direct panel
    /// reaches: the card stands left of it.
    taken: f32,
    /// Where the card was drawn.
    card: Rc<Cell<Bounds<Pixels>>>,
}

impl Global for Corner {}

/// The dock tells how much of its corner is in use, on every draw.
pub(super) fn corner_taken(width: f32, cx: &mut App) {
    cx.default_global::<Corner>().taken = width;
}

/// Whether a press at `at` is on the card: it is not a click away from what
/// is open beside it.
pub(super) fn on_card(at: Point<Pixels>, cx: &App) -> bool {
    cx.try_global::<Corner>()
        .is_some_and(|c| c.card.get().contains(&at))
}

/// Whether a join of `channel` in `session` may go out now: its socket is
/// up, and the user is not in that call yet.
pub(super) fn may_join(m: &ViewModels, session: SessionId, channel: ChannelId, cx: &App) -> bool {
    let connected =
        (m.servers.read(cx).entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected);
    m.voice.read(cx).joins_on_click(session, channel, connected)
}

/// The card; draws nothing while no call rings.
pub struct CallCard {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    /// Draws the time left again, while a call rings.
    tick: Option<Task<()>>,
    _subscriptions: [Subscription; 6],
}

impl CallCard {
    /// The card over `models`; `chat` answers the calls.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (calls, servers, voice) = (m.calls.clone(), m.servers.clone(), m.voice.clone());
        let (direct, members, navigator) = (
            m.direct.clone(),
            m.shown_members().clone(),
            m.navigator.clone(),
        );
        let mut this = Self {
            models,
            chat,
            tick: None,
            _subscriptions: [
                cx.observe(&calls, |this, _, cx| this.follow(cx)),
                cx.observe(&servers, |this, _, cx| this.changed(cx)),
                cx.observe(&voice, |this, _, cx| this.changed(cx)),
                cx.observe(&direct, |this, _, cx| this.changed(cx)),
                cx.observe(&members, |this, _, cx| this.changed(cx)),
                cx.observe(&navigator, |this, _, cx| this.changed(cx)),
            ],
        };
        this.follow(cx);
        this
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            cx.notify();
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.ringing(cx).is_none() {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// The call that rings here.
    pub fn ringing(&self, cx: &App) -> Option<(SessionId, IncomingCall)> {
        let (session, ring) = self.models.read(cx).calls.read(cx).incoming()?;
        Some((session, ring.clone()))
    }

    /// Picks up the newest call. While the socket is down the call goes on
    /// ringing, for a next try.
    pub fn accept(&self, cx: &mut App) {
        if let Some((session, ring)) = self.ringing(cx) {
            self.answer((session, ring.channel), true, cx);
        }
    }

    /// Does not pick up the newest call, and says so.
    pub fn decline(&self, cx: &mut App) {
        if let Some((session, ring)) = self.ringing(cx) {
            self.answer((session, ring.channel), false, cx);
        }
    }

    /// Picks up `call` or declines it, if it still rings.
    fn answer(&self, call: (SessionId, ChannelId), pick_up: bool, cx: &mut App) {
        let (session, channel) = call;
        let m = self.models.read(cx);
        let rings = (m.calls.read(cx).rings().iter()).any(|(s, r)| (*s, r.channel) == call);
        if !rings {
            return;
        }
        if !pick_up {
            self.chat.decline_call(session, channel, cx);
        } else if may_join(m, session, channel, cx) {
            self.chat.answer_call(session, channel, cx);
        }
    }

    /// The call the card shows: the newest one that no panel on screen does.
    fn unseen(&self, window: &Window, cx: &App) -> Option<(SessionId, IncomingCall)> {
        let m = self.models.read(cx);
        let rings = m.calls.read(cx).rings();
        rings
            .into_iter()
            .find(|(s, r)| !panel_shows(m, *s, r.channel, window, cx))
            .map(|(s, r)| (s, r.clone()))
    }

    /// Answers `call`, whatever rings by the time of the click.
    fn on_answer(
        call: (SessionId, ChannelId),
        pick_up: bool,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let card = cx.entity().downgrade();
        move |_, cx| {
            if let Some(card) = card.upgrade() {
                card.update(cx, |card, cx| card.answer(call, pick_up, cx));
            }
        }
    }

    /// Where the card's right edge is, from the window's.
    fn right(&self, window: &Window, cx: &App) -> f32 {
        let edge = f32::from(Theme::of(cx).space.s2);
        let nav = self.models.read(cx).navigator.read(cx);
        let taken = (cx.try_global::<Corner>())
            .filter(|c| c.taken > 0. && nav.main().kind() == RouteKind::Server)
            .filter(|_| nav.settings().is_none())
            .map_or(0., |c| c.taken + edge);
        let room = f32::from(window.viewport_size().width) - CARD_W - edge;
        // No room beside it: over it, a call does not wait.
        if edge + taken <= room {
            edge + taken
        } else {
            edge
        }
    }
}

/// Who calls, as the card says it.
struct Caller {
    title: SharedString,
    avatar: SharedString,
    picture: Option<AvatarPicture>,
    status: Option<UserStatus>,
    line: SharedString,
}

fn caller(m: &ViewModels, session: SessionId, ring: &IncomingCall, left: u64, cx: &App) -> Caller {
    let direct = m.direct.read(cx);
    let entry = direct.entry(session, ring.channel);
    let peer = entry.and_then(|e| e.row.peers.iter().find(|p| p.id == ring.from));
    let name = peer.map_or(&ring.username, |p| {
        if p.display_name.is_empty() {
            &p.username
        } else {
            &p.display_name
        }
    });
    let name = UserText::new(name.to_string()).0;
    let picture = m
        .avatar_of(session, ring.from, cx)
        .and_then(|a| avatar_picture(session, &a, Spot("caller", ring.from.get())));
    let seconds = left.to_string();
    if let Some(group) = entry.filter(|e| e.row.is_group) {
        let title = SharedString::from(group.title.to_string());
        return Caller {
            avatar: name.clone(),
            picture,
            title,
            status: None,
            line: Text::new(Key::CallGroupIsCalling)
                .arg("name", name)
                .arg("seconds", seconds)
                .resolve(),
        };
    }
    let status = entry.map(|e| peer_status(m, session, e, cx));
    Caller {
        title: entry.map_or_else(|| name.clone(), |e| SharedString::from(e.title.to_string())),
        avatar: name,
        picture,
        status,
        line: Text::new(Key::CallIsCallingYou)
            .arg("seconds", seconds)
            .resolve(),
    }
}

impl Render for CallCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = Rc::clone(&cx.default_global::<Corner>().card);
        // One place to answer: the DM's own panel, where it is on screen.
        let Some((session, ring)) = self.unseen(window, cx) else {
            bounds.set(Bounds::default());
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let left = (ring.until).saturating_duration_since(cx.background_executor().now());
        let part = (left.as_secs_f32() / RING.as_secs_f32()).min(1.);
        let who = caller(m, session, &ring, left.as_secs_f32().ceil() as u64, cx);
        let ready = may_join(m, session, ring.channel, cx);
        let server = CallServer::of(m, session, cx).map(CallServer::strong);
        let mut avatar = Avatar::new(who.avatar, px(40.))
            .picture(who.picture)
            .ring(c.green);
        if let Some(status) = who.status {
            avatar = avatar.status(status, c.bg_secondary);
        }
        let call = (session, ring.channel);
        let card = div()
            // Another call's card is another element: a press that began on
            // this one is no click there.
            .id(SharedString::from(format!(
                "call-card-{session:?}-{}",
                ring.channel
            )))
            .debug_selector(|| "call-card".into())
            .occlude()
            .absolute()
            .right(px(self.right(window, cx)))
            .bottom(t.layout.bottom_bar_height + t.space.s2)
            .w(px(CARD_W))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .border_1()
            .border_color(c.border_strong)
            .bg(c.bg_secondary)
            .shadow_lg()
            .overflow_hidden()
            .child(probe(bounds))
            .child(
                div()
                    .p(px(14.))
                    .pb(px(12.))
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .child(avatar)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.text.md)
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(c.header_primary)
                                    .child(who.title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.text.xs)
                                    .text_color(c.text_muted)
                                    .child(who.line),
                            )
                            .children(server),
                    ),
            )
            .child(
                div()
                    .px(px(14.))
                    .pb(px(14.))
                    .flex()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .debug_selector(|| "call-card-accept".into())
                            .child(
                                Button::new(
                                    "call-card-accept",
                                    ButtonKind::Success,
                                    Text::new(Key::CallAccept),
                                )
                                .leading_icon(IconName::Phone)
                                .full_width()
                                .disabled(!ready)
                                .on_click(Self::on_answer(call, true, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .debug_selector(|| "call-card-decline".into())
                            .child(
                                Button::new(
                                    "call-card-decline",
                                    ButtonKind::Danger,
                                    Text::new(Key::CallDecline),
                                )
                                .leading_icon(IconName::PhoneOff)
                                .full_width()
                                .on_click(Self::on_answer(call, false, cx)),
                            ),
                    ),
            )
            .child(
                // Inside the round corners, which GPUI does not clip to.
                div().mx(t.radius.lg).h(px(3.)).bg(c.bg_input).child(
                    div()
                        .h_full()
                        .w(gpui::relative(part))
                        .when(part > 0., |d| d.bg(c.green)),
                ),
            );
        // Deferred: a video over the whole screen is too, and this comes
        // after it.
        deferred(card).into_any_element()
    }
}
