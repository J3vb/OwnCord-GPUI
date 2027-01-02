//! The DM popup's size (design UI-12, a port of the current client's
//! `popupSize.ts`): the clamp rules as pure functions, and the dock's drag
//! and keyboard handling of the three resize handles.
//!
//! The popup is anchored at its bottom-right corner, so the top edge grows
//! its height, the left edge its width, and the top-left corner both.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, DispatchPhase, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, px,
};
use owncord_ui::finger::finger_drags;
use owncord_ui::{Key, Text, Theme};

use super::direct::DirectDock;

/// The default size, and the smallest a window with room draws.
pub(super) const DEFAULT: PopupSize = PopupSize { w: 380., h: 470. };
/// The least the popup shrinks to when the window has little room.
pub(super) const FLOOR: f32 = 240.;
/// One arrow key press, and one with Shift.
pub(super) const STEP: f32 = 16.;
pub(super) const STEP_BIG: f32 = 64.;
/// The gap kept between the popup and the page's edges.
pub(super) const MARGIN: f32 = 8.;
/// The thickness of an edge handle, and the side of the corner handle.
pub(super) const EDGE: f32 = 6.;
const CORNER: f32 = 14.;

/// A popup's width and height in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PopupSize {
    pub(super) w: f32,
    pub(super) h: f32,
}

/// A resize handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handle {
    /// The top edge: the height.
    Top,
    /// The left edge: the width.
    Left,
    /// The top-left corner: both.
    Corner,
}

impl Handle {
    pub(super) const ALL: [Self; 3] = [Self::Top, Self::Left, Self::Corner];

    pub(super) fn index(self) -> usize {
        match self {
            Self::Top => 0,
            Self::Left => 1,
            Self::Corner => 2,
        }
    }

    fn width(self) -> bool {
        self != Self::Top
    }

    fn height(self) -> bool {
        self != Self::Left
    }
}

/// `want` held to what the window allows. `max` is the room; a window too
/// small for the default draws the popup smaller, never under [`FLOOR`].
pub(super) fn clamp_size(want: PopupSize, max: PopupSize) -> PopupSize {
    let one = |want: f32, default: f32, room: f32| {
        let lo = default.min(room).max(FLOOR);
        want.clamp(lo, room.max(lo))
    };
    PopupSize {
        w: one(want.w, DEFAULT.w, max.w),
        h: one(want.h, DEFAULT.h, max.h),
    }
}

/// The most room the popup has: its right edge minus the margin wide, and
/// from the top bar's bottom to the bottom bar's top minus the margin high.
/// `page` is the window, `popup_right` the distance from the window's right
/// edge to the popup's, `bars` the top bar's and the bottom bar's heights.
pub(super) fn max_size(page: PopupSize, popup_right: f32, bars: (f32, f32)) -> PopupSize {
    PopupSize {
        w: page.w - popup_right - MARGIN,
        h: page.h - bars.0 - bars.1 - MARGIN,
    }
}

/// A key the handles take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeKey {
    Left,
    Up,
    Right,
    Down,
    Home,
}

impl ResizeKey {
    pub(super) fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "left" => Self::Left,
            "up" => Self::Up,
            "right" => Self::Right,
            "down" => Self::Down,
            "home" => Self::Home,
            _ => return None,
        })
    }
}

/// The size after `key` on `handle`: Left and Up grow by [`STEP`] ([`STEP_BIG`]
/// with `big`), Right and Down shrink, Home is the default. A handle moves
/// only the sizes it owns. `None` when the key changes nothing there.
pub(super) fn size_after_key(
    cur: PopupSize,
    key: ResizeKey,
    big: bool,
    handle: Handle,
    max: PopupSize,
) -> Option<PopupSize> {
    let step = if big { STEP_BIG } else { STEP };
    let mut next = cur;
    match key {
        ResizeKey::Home => next = DEFAULT,
        ResizeKey::Left if handle.width() => next.w += step,
        ResizeKey::Right if handle.width() => next.w -= step,
        ResizeKey::Up if handle.height() => next.h += step,
        ResizeKey::Down if handle.height() => next.h -= step,
        _ => return None,
    }
    Some(clamp_size(next, max))
}

/// The size of a drag of `handle` that started at `start` and moved the
/// pointer `dx` right and `dy` down: moving left or up grows the popup.
pub(super) fn size_after_drag(
    start: PopupSize,
    (dx, dy): (f32, f32),
    handle: Handle,
    max: PopupSize,
) -> PopupSize {
    let mut next = start;
    if handle.width() {
        next.w -= dx;
    }
    if handle.height() {
        next.h -= dy;
    }
    clamp_size(next, max)
}

/// Follows a drag across the whole window: `moved` gets the pointer and
/// whether the left button is still held, `released` runs when it comes up.
pub(super) fn follow_pointer(
    moved: impl Fn(Point<Pixels>, bool, &mut Window, &mut App) + 'static,
    released: impl Fn(&mut App) + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let held = ev.pressed_button == Some(MouseButton::Left);
                    moved(ev.position, held, window, cx);
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    released(cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

/// A drag in progress.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drag {
    handle: Handle,
    from: Point<Pixels>,
    start: PopupSize,
}

impl DirectDock {
    /// The room the popup has at `right` px from the dock's right edge.
    pub(super) fn popup_room(&self, right: f32, window: &Window, cx: &gpui::App) -> PopupSize {
        let t = Theme::of(cx);
        let view = owncord_ui::room(window);
        max_size(
            PopupSize {
                w: f32::from(view.width),
                h: f32::from(view.height),
            },
            // The dock ends one gap before the window's edge.
            right + f32::from(t.layout.frame_gap),
            (
                f32::from(t.layout.above_panels(view)),
                f32::from(t.layout.below_panels()),
            ),
        )
    }

    /// The size the popup is drawn at: the one being dragged, else the
    /// one chosen on this server, else the default, held to the room.
    pub(super) fn popup_size_now(&self, cx: &App) -> PopupSize {
        let chosen = self
            .live_size
            .or_else(|| {
                let m = self.models.read(cx);
                let (w, h) = m.layout.read(cx).dm_popup(&self.server(cx)?)?;
                let (w, h) = (w as f32, h as f32);
                Some(PopupSize { w, h })
            })
            .unwrap_or(DEFAULT);
        clamp_size(chosen, self.popup_max)
    }

    /// The key of the server shown.
    fn server(&self, cx: &App) -> Option<Arc<str>> {
        let m = self.models.read(cx);
        m.server_key(m.navigator.read(cx).session()?, cx).cloned()
    }

    fn commit_size(&mut self, size: Option<PopupSize>, cx: &mut Context<Self>) {
        self.live_size = None;
        // The default is no choice: a window with more room may show more.
        let size = size
            .filter(|s| *s != DEFAULT)
            .map(|s| (s.w.round() as u32, s.h.round() as u32));
        if let Some(server) = self.server(cx) {
            let layout = self.models.read(cx).layout.clone();
            layout.update(cx, |l, _| l.set_dm_popup(&server, size));
        }
        cx.notify();
    }

    fn start_drag(&mut self, handle: Handle, from: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag = Some(Drag {
            handle,
            from,
            start: self.popup_size_now(cx),
        });
        cx.notify();
    }

    fn drag_to(&mut self, to: Point<Pixels>, left_down: bool, cx: &mut Context<Self>) {
        let Some(d) = self.drag else {
            return;
        };
        if !left_down {
            // The button came up where we saw nothing (outside the window).
            self.end_drag(cx);
            return;
        }
        let delta = (f32::from(to.x - d.from.x), f32::from(to.y - d.from.y));
        self.live_size = Some(size_after_drag(d.start, delta, d.handle, self.popup_max));
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            // A press that never moved changes nothing.
            if let Some(size) = self.live_size.take() {
                self.commit_size(Some(size), cx);
            }
            cx.notify();
        }
    }

    /// An arrow key or Home on a focused handle.
    fn resize_key(&mut self, handle: Handle, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let Some(key) = ResizeKey::parse(&k.key) else {
            return;
        };
        cx.stop_propagation();
        let cur = self.popup_size_now(cx);
        let Some(next) = size_after_key(cur, key, k.modifiers.shift, handle, self.popup_max) else {
            return;
        };
        // Home goes back to the default for good, not to a size equal to it.
        let keep = (key != ResizeKey::Home).then_some(next);
        self.commit_size(keep, cx);
    }

    /// The three handles, and while one is dragged the window-wide
    /// listeners that follow the pointer wherever it goes.
    pub(super) fn resize_handles(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = Theme::of(cx).colors;
        let dock = cx.entity().downgrade();
        let mut out: Vec<AnyElement> = Handle::ALL
            .iter()
            .map(|&handle| {
                let focus = self.resize_focus[handle.index()].clone();
                let focused = focus.is_focused(window);
                let name = match handle {
                    Handle::Top => "dm-resize-top",
                    Handle::Left => "dm-resize-left",
                    Handle::Corner => "dm-resize-corner",
                };
                let base = div()
                    .id(name)
                    .debug_selector(move || name.into())
                    .absolute()
                    .track_focus(&focus)
                    .tooltip(owncord_ui::kit::tooltip(Text::new(Key::DmResize).resolve()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            // A double click goes back to the default, as
                            // Home does.
                            if ev.click_count == 2 {
                                this.drag = None;
                                this.commit_size(None, cx);
                            } else {
                                this.start_drag(handle, ev.position, cx);
                            }
                        }),
                    )
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                        this.resize_key(handle, ev, cx);
                    }));
                let base = match handle {
                    Handle::Top => base
                        .top_0()
                        .left(px(CORNER))
                        .right_0()
                        .h(px(EDGE))
                        .cursor_ns_resize(),
                    Handle::Left => base
                        .left_0()
                        .top(px(CORNER))
                        .bottom_0()
                        .w(px(EDGE))
                        .cursor_ew_resize(),
                    Handle::Corner => base.top_0().left_0().size(px(CORNER)).cursor_nwse_resize(),
                };
                let base = base.child(finger_drags());
                if focused {
                    base.bg(c.accent).into_any_element()
                } else {
                    base.into_any_element()
                }
            })
            .collect();
        if self.drag.is_some() {
            let (moving, ending) = (dock.clone(), dock);
            out.push(follow_pointer(
                move |to, held, _, cx| drop(moving.update(cx, |d, cx| d.drag_to(to, held, cx))),
                move |cx| drop(ending.update(cx, |d, cx| d.end_drag(cx))),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn sz(w: f32, h: f32) -> PopupSize {
        PopupSize { w, h }
    }
    const ROOM: PopupSize = sz(1000., 700.);

    #[test]
    fn a_size_is_held_between_the_default_and_the_room() {
        // Under the default: the default; over the room: the room.
        assert_eq!(clamp_size(sz(100., 100.), ROOM), DEFAULT);
        assert_eq!(clamp_size(sz(5000., 5000.), ROOM), ROOM);
        assert_eq!(clamp_size(sz(500., 600.), ROOM), sz(500., 600.));
    }

    #[test]
    fn a_small_window_draws_it_smaller_down_to_the_floor() {
        let small = sz(300., 350.);
        assert_eq!(clamp_size(DEFAULT, small), small, "drawn smaller");
        assert_eq!(clamp_size(sz(600., 600.), small), small);
        // Under the floor the floor stays, even if it overflows.
        assert_eq!(clamp_size(DEFAULT, sz(100., 50.)), sz(FLOOR, FLOOR));
        // Each side on its own.
        assert_eq!(clamp_size(DEFAULT, sz(1000., 300.)), sz(380., 300.));
    }

    #[test]
    fn widening_the_window_brings_the_chosen_size_back() {
        let chosen = sz(700., 600.);
        assert_eq!(clamp_size(chosen, sz(500., 400.)), sz(500., 400.));
        assert_eq!(clamp_size(chosen, ROOM), chosen);
    }

    #[test]
    fn the_room_is_the_page_less_the_bars_and_a_margin() {
        let room = max_size(sz(1280., 720.), 300., (40., 52.));
        assert_eq!(room, sz(1280. - 300. - MARGIN, 720. - 40. - 52. - MARGIN));
    }

    #[test]
    fn arrow_keys_step_by_sixteen_or_sixty_four_with_shift() {
        let cur = sz(500., 500.);
        let key = |k, big, h| size_after_key(cur, k, big, h, ROOM);
        assert_eq!(
            key(ResizeKey::Left, false, Handle::Left),
            Some(sz(516., 500.))
        );
        assert_eq!(
            key(ResizeKey::Right, false, Handle::Left),
            Some(sz(484., 500.))
        );
        assert_eq!(key(ResizeKey::Up, false, Handle::Top), Some(sz(500., 516.)));
        assert_eq!(
            key(ResizeKey::Down, true, Handle::Top),
            Some(sz(500., 470.)),
            "436 is under the default, which is the least"
        );
        assert_eq!(
            key(ResizeKey::Left, true, Handle::Corner),
            Some(sz(564., 500.))
        );
        // A handle ignores the other axis' keys.
        assert_eq!(key(ResizeKey::Up, false, Handle::Left), None);
        assert_eq!(key(ResizeKey::Left, false, Handle::Top), None);
    }

    #[test]
    fn home_is_the_default_and_steps_stop_at_the_limits() {
        let cur = sz(900., 650.);
        for h in Handle::ALL {
            assert_eq!(
                size_after_key(cur, ResizeKey::Home, false, h, ROOM),
                Some(DEFAULT)
            );
        }
        let at_max = sz(1000., 700.);
        assert_eq!(
            size_after_key(at_max, ResizeKey::Left, true, Handle::Corner, ROOM),
            Some(at_max)
        );
        assert_eq!(
            size_after_key(DEFAULT, ResizeKey::Right, false, Handle::Left, ROOM),
            Some(DEFAULT)
        );
    }

    #[test]
    fn dragging_up_and_left_grows_and_a_handle_owns_its_axis() {
        let d = |dx, dy, h| size_after_drag(DEFAULT, (dx, dy), h, ROOM);
        assert_eq!(d(-50., -30., Handle::Corner), sz(430., 500.));
        assert_eq!(d(-50., -30., Handle::Top), sz(380., 500.));
        assert_eq!(d(-50., -30., Handle::Left), sz(430., 470.));
        // Past the room: held at it. Back past the start: the default.
        assert_eq!(d(-5000., -5000., Handle::Corner), ROOM);
        assert_eq!(d(500., 500., Handle::Corner), DEFAULT);
    }

    #[test]
    fn keys_parse() {
        assert_eq!(ResizeKey::parse("home"), Some(ResizeKey::Home));
        assert_eq!(ResizeKey::parse("a"), None);
    }
}
