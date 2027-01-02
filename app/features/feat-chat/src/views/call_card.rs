//! The card of a DM call that rings (UI-223): who calls, their status, the
//! last message, how long it still rings, and Accept, Join with video and
//! Decline, at the top right. It is drawn over every screen, also for a
//! server that is not on screen, and while the ringing DM shows its own call
//! panel it stays away.
//!
//! How it looks, what it says and when it answers follow J3vb/OwnCord
//! (AGPL-3.0) `Client/src/features/direct-messages/incomingCallDeck.ts`,
//! `IncomingCallBanner.ts` and `dmCalls.ts` (`acceptRing`) beside it, and
//! `Client/src/styles/app/deck-call.css`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Point, Render, SharedString, Styled as _, Subscription, Task, Window, deferred, div,
    px,
};
use owncord_client::types::{ChannelId, IncomingCall, SessionId};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, Toast, ToastKind};
use owncord_viewmodel::{ConnectionBadge, ViewModels, now_unix};

use super::call_panel::panel_shows;
use super::call_server::CallServer;
use super::dm_data::last_message;
use super::messages::Names;
use super::probes::probe;
use super::rich::NameIndex;
use crate::ChatActions;

mod parts;

use parts::{caller, head, keys, meta, who};

/// The card's width.
const CARD_W: f32 = 314.;
/// The height of its buttons.
const BUTTON_H: f32 = 34.;
/// How long a call rings (`RING_TIMEOUT_MS` of `lib/voice/callRing.ts`).
const RING: Duration = Duration::from_secs(30);
/// How often the time left is drawn again.
const TICK: Duration = Duration::from_millis(500);

/// One ring: its call, and when it stops.
type Rung = (SessionId, ChannelId, Instant);

/// Where the card was drawn.
#[derive(Default)]
struct Drawn(Rc<Cell<Bounds<Pixels>>>);

impl Global for Drawn {}

/// How a call is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Accept,
    WithVideo,
    Decline,
}

/// Whether a press at `at` is on the card: it is not a click away from what
/// is open beside it.
pub(super) fn on_card(at: Point<Pixels>, cx: &App) -> bool {
    cx.try_global::<Drawn>()
        .is_some_and(|card| card.0.get().contains(&at))
}

/// Whether a join of `channel` in `session` may go out now: its socket is
/// up, and the user is not in that call yet.
pub(super) fn may_join(m: &ViewModels, session: SessionId, channel: ChannelId, cx: &App) -> bool {
    let connected = connected(m, session, cx);
    m.voice.read(cx).joins_on_click(session, channel, connected)
}

fn connected(m: &ViewModels, session: SessionId, cx: &App) -> bool {
    let entry = m.servers.read(cx).entry(session);
    entry.is_some_and(|e| e.badge == ConnectionBadge::Connected)
}

/// The card; draws nothing while no call rings.
pub struct CallCard {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    /// The names in the last message.
    names: Names,
    /// The line of the last message, as it was when the call came: the
    /// message that the call itself writes says nothing new.
    last: Option<(Rung, Option<SharedString>)>,
    /// Draws the time left again, while a call rings.
    tick: Option<Task<()>>,
    _subscriptions: [Subscription; 7],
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
        let grid = m.call_grid.clone();
        let mut this = Self {
            models,
            chat,
            names: Names::default(),
            last: None,
            tick: None,
            _subscriptions: [
                cx.observe(&calls, |this, _, cx| this.follow(cx)),
                cx.observe(&servers, |this, _, cx| this.changed(cx)),
                cx.observe(&voice, |this, _, cx| this.changed(cx)),
                cx.observe(&direct, |this, _, cx| this.changed(cx)),
                cx.observe(&members, |this, _, cx| this.changed(cx)),
                cx.observe(&navigator, |this, _, cx| this.changed(cx)),
                // A tile over the whole window hides the panels.
                cx.observe(&grid, |this, _, cx| this.changed(cx)),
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
            self.answer((session, ring.channel), Answer::Accept, cx);
        }
    }

    /// Does not pick up the newest call, and says so.
    pub fn decline(&self, cx: &mut App) {
        if let Some((session, ring)) = self.ringing(cx) {
            self.answer((session, ring.channel), Answer::Decline, cx);
        }
    }

    /// Picks up `call` or declines it, if it still rings. While the server is
    /// away it goes on ringing, for the next try.
    fn answer(&self, call: (SessionId, ChannelId), answer: Answer, cx: &mut App) {
        let (session, channel) = call;
        let m = self.models.read(cx);
        let rings = (m.calls.read(cx).rings().iter()).any(|(s, r)| (*s, r.channel) == call);
        if !rings {
            return;
        }
        if answer == Answer::Decline {
            self.chat.decline_call(session, channel, cx);
        } else if !connected(m, session, cx) {
            Toast::new(ToastKind::Error, Text::new(Key::CallNoAnswerNow)).show(cx);
        } else if !may_join(m, session, channel, cx) {
            // The user is on their way into it.
        } else if answer == Answer::WithVideo {
            self.chat.answer_call_with_video(session, channel, cx);
        } else {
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

    /// A button that answers `call`, whatever rings by the time of the click.
    fn button(
        call: (SessionId, ChannelId),
        (id, answer, kind, label): (&'static str, Answer, ButtonKind, Key),
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (t, card) = (Theme::of(cx), cx.entity().downgrade());
        let mut button = Button::new(id, kind, Text::new(label)).full_width();
        if answer == Answer::WithVideo {
            button = button.boxed(BUTTON_H, t.colors.bg_active, cx);
        } else {
            button = button.high(BUTTON_H, cx);
        }
        div()
            .flex_auto()
            .debug_selector(move || id.into())
            .child(button.on_click(move |_, cx| {
                if let Some(card) = card.upgrade() {
                    card.update(cx, |card, cx| card.answer(call, answer, cx));
                }
            }))
    }

    /// The last message from before `ring`.
    fn kept_line(
        &mut self,
        session: SessionId,
        ring: &IncomingCall,
        cx: &App,
    ) -> Option<SharedString> {
        let rung = (session, ring.channel, ring.until);
        if self.last.as_ref().is_none_or(|(of, _)| *of != rung) {
            self.last = Some((rung, self.last_line(session, ring, cx)));
        }
        self.last.as_ref().and_then(|(_, line)| line.clone())
    }

    /// The last message of the ringing conversation as one line.
    fn last_line(&self, session: SessionId, ring: &IncomingCall, cx: &App) -> Option<SharedString> {
        let m = self.models.read(cx);
        let entry = m.direct.read(cx).entry(session, ring.channel)?;
        // Only the server on screen has its names at hand.
        let names = if m.shown_members().read(cx).session() == Some(session) {
            NameIndex::renew(&self.names, m, cx);
            Rc::clone(&self.names.borrow())
        } else {
            Rc::default()
        };
        let line = last_message(m, session, entry, &names, now_unix(), cx);
        Some(Text::new(Key::CallCardLast).arg("text", line).resolve())
    }
}

impl Render for CallCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = Rc::clone(&cx.default_global::<Drawn>().0);
        // One place to answer: the DM's own panel, where it is on screen.
        let Some((session, ring)) = self.unseen(window, cx) else {
            drawn.set(Bounds::default());
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let left = (ring.until).saturating_duration_since(cx.background_executor().now());
        let part = (left.as_secs_f32() / RING.as_secs_f32()).min(1.);
        let caller = caller(m, session, &ring, cx);
        let server = CallServer::of(m, session, cx).map(CallServer::strong);
        let call = (session, ring.channel);
        let newest = m.calls.read(cx).incoming();
        let answered_by_keys = newest.is_some_and(|(s, r)| (s, r.channel) == call);
        let last = self.kept_line(session, &ring, cx);
        let answers = [
            (
                "call-card-accept",
                Answer::Accept,
                ButtonKind::Success,
                Key::CallAccept,
            ),
            (
                "call-card-video",
                Answer::WithVideo,
                ButtonKind::Secondary,
                Key::CallJoinWithVideo,
            ),
            (
                "call-card-decline",
                Answer::Decline,
                ButtonKind::Danger,
                Key::CallDecline,
            ),
        ];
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
            .top(t.layout.above_panels(window.viewport_size()))
            .right(t.layout.frame_gap)
            .w(px(CARD_W))
            .flex()
            .flex_col()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_strong)
            .bg(c.bg_secondary)
            .shadow_md()
            .overflow_hidden()
            .text_size(t.text.md)
            .child(probe(drawn))
            .child(head(caller.group, &t))
            .child(who(&caller, server, &t))
            .child(meta(caller.status, last, &t))
            .child(
                div()
                    .mx(px(12.))
                    .h(px(3.))
                    .bg(c.bg_active)
                    .child(div().h_full().w(gpui::relative(part)).bg(c.green)),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(6.))
                    .flex()
                    .gap(px(6.))
                    .children(answers.map(|answer| Self::button(call, answer, cx))),
            )
            // The keys answer the call that rings last, which its own panel
            // may show.
            .children(answered_by_keys.then(|| keys(cx)));
        // Deferred: a video over the whole screen is too, and this comes
        // after it.
        deferred(card).into_any_element()
    }
}
