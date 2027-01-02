//! The ring that turns while something loads, as `.spinner` of the current
//! client (`Client/src/styles/login.css`): faint, with a quarter of it lit.

use std::f32::consts::{FRAC_PI_4, TAU};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Hsla, IntoElement as _, ParentElement as _,
    PathBuilder, Styled as _, canvas, div, point, px,
};

/// How long one turn takes.
const TURN: Duration = Duration::from_millis(600);
/// How much of the colour the unlit part has.
const FAINT: f32 = 0.3;

/// A ring of `size` with a line of `line`, in `color`. It stands still where
/// the user wants less motion.
pub fn turning_ring(size: f32, line: f32, color: Hsla, cx: &App) -> AnyElement {
    let ring = div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .border(px(line))
        .border_color(color.opacity(FAINT));
    if cx.reduce_motion() {
        return ring.child(lit(size, line, color, 0.)).into_any_element();
    }
    ring.with_animation(
        "turning-ring",
        Animation::new(TURN).repeat(),
        move |r, at| r.child(lit(size, line, color, at)),
    )
    .into_any_element()
}

/// The lit quarter, `at` of a turn past the top.
fn lit(size: f32, line: f32, color: Hsla, at: f32) -> impl gpui::IntoElement {
    canvas(
        |_, _, _| {},
        move |b, (), window, _| {
            let r = (size - line) / 2.;
            let middle = b.center();
            let on_ring =
                |turn: f32| point(middle.x + px(r * turn.sin()), middle.y - px(r * turn.cos()));
            let top = at * TAU;
            let mut path = PathBuilder::stroke(px(line));
            path.move_to(on_ring(top - FRAC_PI_4));
            let radii = point(px(r), px(r));
            path.arc_to(radii, px(0.), false, true, on_ring(top + FRAC_PI_4));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    // From the outer edge: the border lies around the inside.
    .inset(px(-line))
}
