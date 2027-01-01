//! A bar whose place is picked with the pointer: how far a clip is, how loud
//! clips play.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, SharedString, Stateful, Styled as _,
    canvas, div, px, relative,
};
use owncord_ui::finger::finger_drags;

/// The colors of a [`bar`].
#[derive(Clone, Copy)]
pub(crate) struct BarColors {
    /// Of the whole bar.
    pub(crate) all: Hsla,
    /// Of the part up to its place.
    pub(crate) done: Hsla,
}

/// A thin bar filled up to `fraction`. A press on it, or a drag along it,
/// calls `set` with the place, 0 to 1.
pub(crate) fn bar(
    name: String,
    fraction: f32,
    colors: BarColors,
    set: Option<impl Fn(f32, &mut App) + 'static>,
) -> Stateful<gpui::Div> {
    let line = || div().h(px(4.)).rounded(px(2.));
    let done = line()
        .absolute()
        .left_0()
        .top_0()
        .w(relative(fraction.clamp(0., 1.)))
        .bg(colors.done);
    div()
        .id(SharedString::from(name.clone()))
        .debug_selector(move || name)
        .relative()
        .h(px(16.))
        .flex()
        .items_center()
        .child(line().relative().w_full().bg(colors.all).child(done))
        .when_some(set, |d, set| {
            d.cursor_pointer()
                .child(finger_drags())
                .child(press_bar(set))
        })
}

/// Lies over its parent, which needs an id: a press on it calls `set` with
/// the place, 0 to 1, and so does every move until the button is let go, also
/// beside the bar. A press that began elsewhere passes over it.
pub(crate) fn press_bar(set: impl Fn(f32, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, cx| {
            let held = window.use_keyed_state("held", cx, |_, _| Rc::new(Cell::new(false)));
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (hitbox, Rc::clone(held.read(cx)))
        },
        move |bounds, (hitbox, held), window, _| {
            let go = Rc::new(move |x: Pixels, cx: &mut App| {
                if bounds.size.width > px(0.) {
                    set(((x - bounds.left()) / bounds.size.width).clamp(0., 1.), cx);
                }
            });
            let (press, drag) = (Rc::clone(&go), go);
            let (down, moved) = (Rc::clone(&held), Rc::clone(&held));
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase.bubble() && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                    down.set(true);
                    press(e.position.x, cx);
                    // It selects no text, and the keyboard stays where it is.
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase.capture() && moved.get() {
                    if e.dragging() {
                        drag(e.position.x, cx);
                    } else {
                        moved.set(false);
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                if phase.capture() {
                    held.set(false);
                }
            });
        },
    )
    .absolute()
    .size_full()
}
