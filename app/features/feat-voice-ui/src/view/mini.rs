//! The mini player (UI-159): a shared screen the user watches goes on in a
//! small picture over the app while the main pane shows something else.
//!
//! After J3vb/OwnCord `Client/src/features/voice/miniPlayer.ts` (AGPL-3.0).

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, DispatchPhase, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, black, canvas, div, point,
    prelude::FluentBuilder as _, px, size,
};
use owncord_client::types::{SessionId, VideoKind, VideoSource};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::{StreamEnded, ViewModels};

use super::dm_tiles_shown;
use super::plate::{dark, screen_plate, shown_name};
use super::surface::{Shape, Surface, open_in_call};
use super::watching::{ended_cover, say_ended};
use crate::actions::CallActions;

/// Its size, and the least room at its sides.
const SIZE: (f32, f32) = (320., 180.);
const SIDES: f32 = 32.;
/// Where it is first: this far from the right, and above the composer.
const FIRST: (f32, f32) = (16., 120.);
/// How far an arrow key moves it.
const STEP: f32 = 24.;
/// How far the pointer goes before a press is no click.
const SLOP: f32 = 5.;

/// A press on the player: where the pointer and the player were, and whether
/// it moved.
#[derive(Debug, Clone, Copy)]
struct Drag {
    from: Point<Pixels>,
    at: Point<Pixels>,
    moved: bool,
}

/// The screen that plays in it.
struct Playing {
    session: SessionId,
    source: VideoSource,
    surface: Entity<Surface>,
    _subscriptions: [Subscription; 2],
}

/// The player of one window; it draws nothing while no screen goes on.
pub(crate) struct MiniPlayer {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    playing: Option<Playing>,
    /// Its left top corner, once it was moved; it stays there until the app
    /// ends.
    at: Option<Point<Pixels>>,
    drag: Option<Drag>,
    hovered: bool,
    focus: FocusHandle,
    /// What had the focus before.
    back: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

/// `at`, with a player of `of` whole in a window of `room`.
fn inside(at: Point<Pixels>, of: Size<Pixels>, room: Size<Pixels>) -> Point<Pixels> {
    let hold = |at: Pixels, of: Pixels, room: Pixels| at.min(room - of).max(px(0.));
    point(
        hold(at.x, of.width, room.width),
        hold(at.y, of.height, room.height),
    )
}

impl MiniPlayer {
    pub(crate) fn new(
        models: &Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let m = models.read(cx);
        let (grid, voice, navigator) = (m.call_grid.clone(), m.voice.clone(), m.navigator.clone());
        let models = models.clone();
        cx.new(|cx| {
            let subs = vec![
                cx.observe_in(&grid, window, |this: &mut Self, _, window, cx| {
                    this.sync(window, cx);
                }),
                cx.subscribe(&grid, |this, _, over: &StreamEnded, cx| {
                    if this
                        .playing
                        .as_ref()
                        .is_some_and(|p| p.source == over.source)
                    {
                        say_ended(over, cx);
                    }
                }),
                cx.observe_in(&voice, window, |this, _, window, cx| this.sync(window, cx)),
                // A DM's panel may have no room for the tiles any more.
                cx.observe_window_bounds(window, |this, window, cx| this.sync(window, cx)),
                cx.observe_in(&navigator, window, |this, _, window, cx| {
                    this.sync(window, cx);
                }),
            ];
            let mut this = Self {
                models,
                actions,
                playing: None,
                at: None,
                drag: None,
                hovered: false,
                focus: cx.focus_handle().tab_stop(true),
                back: None,
                _subscriptions: subs,
            };
            this.sync(window, cx);
            this
        })
    }

    /// The screen that is to go on: the one that does, else the one on the
    /// stage, else the first that is watched.
    fn wanted(&self, window: &Window, cx: &App) -> Option<(SessionId, VideoSource)> {
        let m = self.models.read(cx);
        let grid = m.call_grid.read(cx);
        let (session, _) = grid.place()?;
        let chosen_away = grid.out() || grid.closed();
        let seen = m.call_open(cx) || dm_tiles_shown(m, window, cx);
        if chosen_away || seen || m.navigator.read(cx).settings().is_some() {
            return None;
        }
        let goes_on = |v: &VideoSource| {
            v.kind == VideoKind::Screen && grid.plays(*v) && !grid.own(*v) && !grid.popped(*v)
        };
        let screens: Vec<_> = grid.videos().filter(goes_on).collect();
        let now = self.playing.as_ref().filter(|p| p.session == session);
        let source = [now.map(|p| p.source), grid.stage()]
            .into_iter()
            .flatten()
            .find(|v| screens.contains(v));
        Some((session, source.or_else(|| screens.first().copied())?))
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.wanted(window, cx);
        if wanted == self.playing.as_ref().map(|p| (p.session, p.source)) {
            // Their name may have changed.
            if wanted.is_some() {
                cx.notify();
            }
            return;
        }
        self.playing = wanted.map(|(session, source)| {
            let surface = open_in_call(self.actions.videos().open(session, source), window, cx);
            let corners = Theme::of(cx).radius.md;
            surface.update(cx, |s, _| s.set_corners(corners));
            Playing {
                session,
                source,
                _subscriptions: [
                    cx.observe(&surface, |_, _, cx| cx.notify()),
                    cx.subscribe(&surface, move |this, _, shape: &Shape, cx| {
                        let grid = this.models.read(cx).call_grid.clone();
                        grid.update(cx, |g, cx| {
                            if g.set_shape(source, shape.0, shape.1) {
                                cx.notify();
                            }
                        });
                    }),
                ],
                surface,
            }
        });
        if self.playing.is_none() {
            self.drag = None;
            self.hovered = false;
            let back = self.back.take();
            if self.focus.contains_focused(window, cx) {
                match back {
                    Some(back) => window.focus(&back, cx),
                    None => window.blur(cx),
                }
            }
        }
        cx.notify();
    }

    fn size(window: &Window) -> Size<Pixels> {
        let width = SIZE.0.min(f32::from(window.viewport_size().width) - SIDES);
        size(px(width), px(width * SIZE.1 / SIZE.0))
    }

    /// Where it is now.
    fn place(&self, window: &Window) -> Point<Pixels> {
        let (of, room) = (Self::size(window), window.viewport_size());
        let first = || {
            point(
                room.width - of.width - px(FIRST.0),
                room.height - of.height - px(FIRST.1),
            )
        };
        inside(self.at.unwrap_or_else(first), of, room)
    }

    fn move_to(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let at = inside(at, Self::size(window), window.viewport_size());
        if self.at.replace(at) != Some(at) {
            cx.notify();
        }
    }

    /// The call view again, with this screen on the stage.
    fn return_to(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.playing.as_ref().map(|p| p.source) else {
            return;
        };
        let models = self.models.clone();
        // Not now: this closes the player, which handles an event.
        cx.defer(move |cx| {
            let grid = models.read(cx).call_grid.clone();
            grid.update(cx, |g, cx| {
                g.set_stage(Some(source));
                cx.notify();
            });
            models.update(cx, |m, cx| m.open_call(cx));
        });
    }

    fn press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.focus.contains_focused(window, cx) {
            self.back = window.focused(cx);
        }
        window.focus(&self.focus, cx);
        self.drag = Some(Drag {
            from: ev.position,
            at: self.place(window),
            moved: false,
        });
        cx.notify();
    }

    fn dragged(&mut self, to: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let by = to - drag.from;
        // Once it moved it is no click, also back where it was.
        drag.moved |= f32::from(by.x).hypot(f32::from(by.y)) >= SLOP;
        if drag.moved {
            let at = drag.at + by;
            self.move_to(at, window, cx);
        }
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        cx.notify();
        if !drag.moved {
            self.return_to(cx);
        }
    }

    /// While the button is down, the whole window moves the player. Called
    /// when it is painted.
    fn follow_drag(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_none() {
            return;
        }
        let me = cx.entity().downgrade();
        let over = me.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                me.update(cx, |this, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.dragged(ev.position, window, cx);
                    } else if this.drag.take().is_some() {
                        // It went up outside the window.
                        cx.notify();
                    }
                })
                .ok();
            }
        });
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                over.update(cx, |this, cx| this.release(cx)).ok();
            }
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let by = match ev.keystroke.key.as_str() {
            "left" => (-STEP, 0.),
            "right" => (STEP, 0.),
            "up" => (0., -STEP),
            "down" => (0., STEP),
            "enter" => {
                cx.stop_propagation();
                self.return_to(cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let at = self.place(window) + point(px(by.0), px(by.1));
        self.move_to(at, window, cx);
    }

    /// Back to the call, a window of its own, and the end of watching.
    fn buttons(&self, source: VideoSource, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, glyph, label: Key| {
            (
                id,
                Button::icon(id, glyph, Text::new(label))
                    .small()
                    .on_dark(cx),
            )
        };
        let me = cx.entity().downgrade();
        let back = move |_: &mut Window, cx: &mut App| {
            me.update(cx, |this, cx| this.return_to(cx)).ok();
        };
        let grid = self.models.read(cx).call_grid.clone();
        let popped = grid.clone();
        let out = move |_: &mut Window, cx: &mut App| {
            popped.update(cx, |g, cx| {
                g.pop_out(source, true);
                cx.notify();
            });
        };
        let stop = move |_: &mut Window, cx: &mut App| {
            grid.update(cx, |g, cx| {
                g.play(source, false);
                cx.notify();
            });
        };
        let (a, b, c) = (
            button("mini-return", IconName::Reply, Key::MiniReturn),
            button("mini-pop-out", IconName::PictureInPicture2, Key::CallPopOut),
            button("mini-stop", IconName::X, Key::CallStopWatching),
        );
        let boxed = |(id, button): (&'static str, Button)| {
            dark(cx).debug_selector(move || id.into()).child(button)
        };
        div()
            .id("mini-buttons")
            .debug_selector(|| "mini-buttons".into())
            // A press on a button is not one on the player.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .flex()
            .gap(px(4.))
            .child(boxed((a.0, a.1.on_click(back))))
            .child(boxed((b.0, b.1.on_click(out))))
            .child(boxed((c.0, c.1.on_click(stop))))
    }

    fn player(&self, playing: &Playing, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let (at, of) = (self.place(window), Self::size(window));
        let grid = self.models.read(cx).call_grid.read(cx);
        let source = playing.source;
        let name = shown_name(grid.person(source.user).or(grid.ended(source)));
        let ended = ended_cover(grid, source, cx);
        let live = ended.is_none();
        let focused = self.focus.contains_focused(window, cx);
        let buttons = (self.hovered && self.drag.is_none_or(|d| !d.moved)) || focused;
        let buttons = buttons.then(|| self.buttons(playing.source, cx));
        let me = cx.entity();
        div()
            .id("mini-player")
            .debug_selector(|| "mini-player".into())
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(of.width)
            .h(of.height)
            // What is under it gets no press.
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                this.hovered = *on;
                cx.notify();
            }))
            .cursor(match self.drag {
                Some(_) => CursorStyle::ClosedHand,
                None => CursorStyle::OpenHand,
            })
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(black())
            .shadow_lg()
            .child(playing.surface.clone())
            .child(owncord_ui::finger::finger_drags())
            .children(ended)
            .child(
                canvas(
                    |_: Bounds<Pixels>, _, _| (),
                    move |_, (), window, cx| {
                        me.update(cx, |this, cx| this.follow_drag(window, cx));
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(screen_plate(name, live, cx).top(px(6.)).left(px(6.)).when(
                buttons.is_some(),
                // Beside the buttons.
                |d| d.max_w(of.width - px(112.)),
            ))
            .children(buttons)
            .into_any_element()
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.playing {
            Some(playing) => self.player(playing, window, cx),
            None => div().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stays_whole_in_the_window() {
        let (of, room) = (size(px(320.), px(180.)), size(px(1000.), px(700.)));
        let at = |x: f32, y: f32| inside(point(px(x), px(y)), of, room);
        assert_eq!(at(100., 100.), point(px(100.), px(100.)));
        assert_eq!(at(-5., 900.), point(px(0.), px(520.)));
        assert_eq!(at(900., -9.), point(px(680.), px(0.)));
        let low = inside(point(px(9.), px(9.)), of, size(px(200.), px(90.)));
        assert_eq!(low, point(px(0.), px(0.)), "its top stays in reach");
    }
}
