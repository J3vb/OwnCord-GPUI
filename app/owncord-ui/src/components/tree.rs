//! The dotted lines of the channel tree: one down the side of a group, and a
//! short one from it to each row.
//!
//! Sizes and colours follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/server-tree.css`.

use gpui::{
    AnyElement, Bounds, Div, Hsla, IntoElement as _, ParentElement as _, Pixels, Styled as _,
    Window, canvas, div, fill, point, px, size,
};

/// How far a group's line is from the edge of the list.
const GROUP: Pixels = px(12.);
/// How far the line of what hangs under a channel is from the group's.
const UNDER: Pixels = px(22.);
/// How long the line to a row is.
const REACH: Pixels = px(9.);

/// Every second pixel of a line, so that the pieces of the rows join.
fn dots(b: Bounds<Pixels>, down: bool, color: Hsla, window: &mut Window) {
    let (from, to) = if down {
        (b.top(), b.bottom())
    } else {
        (b.left(), b.right())
    };
    let mut at = px((f32::from(from) / 2.).ceil() * 2.);
    while at < to {
        let origin = if down {
            point(b.left(), at)
        } else {
            point(at, b.top())
        };
        window.paint_quad(fill(Bounds::new(origin, size(px(1.), px(1.))), color));
        at += px(2.);
    }
}

/// `row` in a group with a name: beside the group's line.
pub fn in_group(row: AnyElement, color: Hsla) -> Div {
    beside_line(GROUP, color).child(row)
}

/// What hangs under a channel, beside a line of its own.
pub fn under_channel(color: Hsla) -> Div {
    beside_line(UNDER, color)
}

fn beside_line(from: Pixels, color: Hsla) -> Div {
    div().relative().ml(from).pl(px(1.)).child(
        canvas(|_, _, _| {}, move |b, (), w, _| dots(b, true, color, w))
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(1.)),
    )
}

/// The line from the group's to the middle of a row.
pub fn tree_line(color: Hsla) -> AnyElement {
    let line = canvas(|_, _, _| {}, move |b, (), w, _| dots(b, false, color, w));
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(line.w(REACH).h(px(1.)))
        .into_any_element()
}
