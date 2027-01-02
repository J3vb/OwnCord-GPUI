//! Sideways swipes of a finger in the narrow layout: the channel list comes
//! in from the left and the member list from the right, under the finger; a
//! swipe back sends an open one away; and a message pulled left is replied to.
//!
//! After J3vb/OwnCord `Client/src/pages/main-page/phoneGestures.ts` and
//! `Client/src/lib/ui/panelDrag.ts` (AGPL-3.0).

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, BackGestureEvent, BackGesturePhase, Context, Div, EntityId, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, ScrollEvent, ScrollSource, Stateful, Styled as _,
    TouchPhase, WeakEntity, Window, canvas, div, px,
};
use owncord_client::types::{MessageKey, MessageRow};
use owncord_ui::Theme;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::Layout;
use owncord_viewmodel::Popout;

use super::{Fold, ServerShell};

mod motion;

pub(in crate::views) use motion::Edge;
use motion::{Held, Lets, Live, REPLIES};

/// The finger that swipes, over the whole of a narrow window.
#[derive(Default)]
pub(crate) struct Swipe {
    /// Nothing has judged the pan of this finger yet.
    fresh: bool,
    /// The pan is a swipe: nothing scrolls by it.
    taken: bool,
    live: Option<Live>,
}

impl Swipe {
    /// Takes a pan that begins, once for each finger: how far it is already
    /// when it goes sideways.
    fn judge(&mut self, ev: &ScrollEvent) -> Option<f32> {
        let by = ev.delta.pixel_delta(px(1.));
        let sideways = ev.source == ScrollSource::Touch && by.x != px(0.);
        let first = sideways && std::mem::take(&mut self.fresh);
        first.then(|| by.x.into())
    }

    fn take(&mut self, held: Held, dx: f32, now: Instant) {
        self.taken = true;
        let mut live = Live::new(held);
        live.follow(dx, now);
        self.live = Some(live);
    }
}

impl ServerShell {
    /// Drops the swipe: the window has room for the channel list now.
    pub(super) fn end_swipe(&mut self) {
        self.swipe.live = None;
    }

    /// How many pixels of the list at `side` are still off its edge, `None`
    /// where it does not show at all.
    pub(in crate::views) fn list_off(
        &self,
        side: Edge,
        window: &Window,
        cx: &App,
    ) -> Option<Pixels> {
        let open = match side {
            Edge::Left => self.sidebar_overlay,
            Edge::Right => self.members_overlay,
        };
        let now = cx.background_executor().now();
        let moving = self.swipe.live.as_ref().and_then(|live| match live.held {
            Held::List { side: s, way, .. } if s == side => {
                let shows = live.drawn(now)?;
                if live.settles() {
                    window.request_animation_frame();
                }
                Some(px(((1. - shows) * way).round()))
            }
            _ => None,
        });
        moving.or_else(|| open.then_some(px(0.)))
    }

    /// How wide the list at `side` is over the chat.
    pub(in crate::views) fn list_width(&self, side: Edge, window: &Window, cx: &App) -> Pixels {
        match side {
            Edge::Right => self.right_width(cx),
            Edge::Left if Self::on_phone(window, cx) => {
                Layout::drawer(window.viewport_size().width)
            }
            Edge::Left => Theme::of(cx).layout.sidebar_width,
        }
    }

    fn list(&self, side: Edge, opening: bool, window: &Window, cx: &App) -> Held {
        let kept = window.insets().effective();
        let edge = match side {
            Edge::Left => kept.left,
            Edge::Right => kept.right,
        };
        Held::List {
            side,
            opening,
            way: (self.list_width(side, window, cx) + edge + Theme::of(cx).layout.frame_gap).into(),
            still: cx.reduce_motion(),
        }
    }

    /// A pan over the chat or over an open list.
    pub(in crate::views) fn on_pan(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if Self::fold(window, cx) != Fold::Narrow {
            return;
        }
        let Some(dx) = self.swipe.judge(ev) else {
            return;
        };
        let (side, opening) = if self.sidebar_overlay {
            (Edge::Left, false)
        } else if self.members_overlay {
            (Edge::Right, false)
        } else if dx > 0. {
            (Edge::Left, true)
        } else {
            (Edge::Right, true)
        };
        // An open list has nowhere further to go.
        if (dx > 0.) != ((side == Edge::Left) == opening) {
            return;
        }
        let held = self.list(side, opening, window, cx);
        self.swipe.take(held, dx, cx.background_executor().now());
        cx.stop_propagation();
        cx.notify();
    }

    /// A pan over the message `row`, which can be replied to.
    fn on_message(
        &mut self,
        ev: &ScrollEvent,
        row: &Arc<MessageRow>,
        list: EntityId,
        cx: &mut App,
    ) {
        if self.sidebar_overlay || self.members_overlay || ev.delta.pixel_delta(px(1.)).x >= px(0.)
        {
            return;
        }
        let Some(dx) = self.swipe.judge(ev) else {
            return;
        };
        let row = Arc::clone(row);
        let now = cx.background_executor().now();
        self.swipe.take(Held::Message { row, list }, dx, now);
        cx.stop_propagation();
        cx.notify(list);
    }

    /// Follows the finger wherever it goes, before anything else sees it.
    pub(super) fn finger(cx: &Context<Self>) -> impl IntoElement + use<> {
        let me = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase.capture() && ev.source == ScrollSource::Touch {
                        drop(me.update(cx, |s, cx| s.follow(ev, window, cx)));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn follow(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.touch_phase == TouchPhase::Started {
            self.swipe.fresh = true;
            self.swipe.taken = false;
            self.swipe.live = None;
            return;
        }
        if !self.swipe.taken {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
        let now = cx.background_executor().now();
        let Some(live) = self.swipe.live.as_mut().filter(|l| !l.settles()) else {
            return;
        };
        let by: f32 = ev.delta.pixel_delta(px(1.)).x.into();
        live.follow(live.dx + by, now);
        self.redraw_swipe(cx);
        match ev.touch_phase {
            TouchPhase::Ended => self.let_go(false, window, cx),
            TouchPhase::Cancelled => self.let_go(true, window, cx),
            _ => {}
        }
    }

    fn redraw_swipe(&self, cx: &mut Context<Self>) {
        match self.swipe.live.as_ref().map(|l| &l.held) {
            Some(Held::Message { list, .. }) => App::notify(cx, *list),
            _ => cx.notify(),
        }
    }

    fn let_go(&mut self, gone: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(live) = self.swipe.live.as_mut() else {
            return;
        };
        match live.let_go(gone, now) {
            Lets::Show(side, shows) => self.show_list(side, shows, window, cx),
            Lets::Reply(row) => self.start_reply(&row, window, cx),
            Lets::Nothing => {}
        }
    }

    fn show_list(&mut self, side: Edge, shows: bool, window: &Window, cx: &mut Context<Self>) {
        self.close_lists();
        if shows {
            self.close_popout(cx);
            match side {
                Edge::Left => self.sidebar_overlay = true,
                Edge::Right => {
                    self.members_overlay = true;
                    if Self::fold(window, cx) == Fold::Narrow {
                        self.close_thread(cx);
                    }
                }
            }
        }
        cx.notify();
    }

    fn over_chat(&self, cx: &App) -> bool {
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        self.sidebar_overlay
            || self.members_overlay
            || self.status_menu
            || self.reaction_picker.is_some()
            || self.thread_pins_of.is_some()
            || nav.thread_panel().is_some()
            || nav.popout_channel(Popout::Pins).is_some()
            || nav.popout_channel(Popout::Threads).is_some()
    }

    fn close_over_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _closed = self.close_reaction_picker(window, cx)
            || self.close_popout(cx)
            || self.close_lists()
            || std::mem::take(&mut self.status_menu)
            || self.close_thread_pins(cx)
            || self.close_thread(cx);
    }

    /// The swipe from the left edge of the screen: closes what lies over the
    /// chat, and with nothing there brings in the channel list.
    pub(in crate::views) fn on_back(
        &mut self,
        ev: &BackGestureEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        match ev.phase {
            BackGesturePhase::Started => {
                self.swipe.live = None;
                if !self.over_chat(cx) {
                    self.swipe.live = Some(Live::new(self.list(Edge::Left, true, window, cx)));
                }
            }
            BackGesturePhase::Progressed => {
                let dx = ev.progress * f32::from(window.viewport_size().width);
                if let Some(live) = self.swipe.live.as_mut() {
                    live.follow(dx, now);
                }
            }
            BackGesturePhase::Committed => {
                if let Some(live) = self.swipe.live.as_mut() {
                    live.settle(1., now);
                    self.show_list(Edge::Left, true, window, cx);
                } else {
                    self.close_over_chat(window, cx);
                }
            }
            BackGesturePhase::Cancelled => {
                if let Some(live) = self.swipe.live.as_mut() {
                    live.settle(0., now);
                }
            }
        }
        cx.notify();
    }
}

/// `el`, a message's row, with `content` in it. A finger pulls the content
/// left off the sign of a reply, for a `row` that takes one.
pub(in super::super) fn pulls_to_reply(
    el: Stateful<Div>,
    content: impl IntoElement,
    row: Option<&Arc<MessageRow>>,
    shell: &WeakEntity<ServerShell>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let Some(row) = row.filter(|_| ServerShell::fold(window, cx) == Fold::Narrow) else {
        return el.child(content);
    };
    let off = (shell.upgrade()).and_then(|s| s.read(cx).pulled(row.key, window, cx));
    let el = match off {
        None => el.child(content),
        Some(off) => el
            .relative()
            .child(div().relative().left(px(off)).child(content))
            .child(reply_sign(-off, cx)),
    };
    let (shell, row, list) = (shell.clone(), Arc::clone(row), window.current_view());
    el.on_scroll(move |ev, _, cx| {
        drop(shell.update(cx, |s, cx| s.on_message(ev, &row, list, cx)));
    })
}

impl ServerShell {
    /// How far the message `key` is from its place.
    fn pulled(&self, key: MessageKey, window: &Window, cx: &App) -> Option<f32> {
        let live = self.swipe.live.as_ref()?;
        let Held::Message { row, .. } = &live.held else {
            return None;
        };
        let off = (row.key == key).then(|| live.drawn(cx.background_executor().now()))??;
        if live.settles() {
            window.request_animation_frame();
        }
        Some(off)
    }
}

fn reply_sign(far: f32, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    let near = (far / REPLIES).min(1.);
    let (ground, ink) = if far >= REPLIES {
        (c.accent, c.on_accent)
    } else {
        (c.bg_tertiary, c.text_muted)
    };
    let scale = 0.6 + 0.4 * near;
    div()
        .debug_selector(|| "swipe-reply".into())
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(16.))
        .w(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .opacity(near)
        .child(
            div()
                .size(px(32. * scale))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(ground)
                .text_color(ink)
                .child(icon(IconName::Reply).size(px(20. * scale))),
        )
}
