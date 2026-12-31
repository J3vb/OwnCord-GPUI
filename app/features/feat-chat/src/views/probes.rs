//! Invisible elements that tell where something is drawn.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, IntoElement, Pixels, Styled as _, canvas, px};

/// An invisible element that records its bounds in `cell` each frame.
pub(super) fn probe(cell: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    // `top_0` and `left_0`: without them an absolute child starts inside
    // its parent's border and padding, short of the parent's own bounds.
    canvas(move |bounds, _, _| cell.set(bounds), |_, (), _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// An invisible element that keeps its width in `cell`: the view it is in,
/// fitted to it, is drawn again when it changes.
pub(super) fn width_probe(cell: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let w = f32::from(bounds.size.width);
            if (cell.get() - w).abs() > 0.5 {
                cell.set(w);
                let view = window.current_view();
                // A frame asked for while this one is drawn is lost (G-583).
                window.defer(cx, move |_, cx| cx.notify(view));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// An invisible element that adds the tab's bounds, and the 6 px its x
/// sticks out by, to the strip `cell` holds each frame.
pub(super) fn tab_probe(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            let mut b = bounds;
            b.origin -= gpui::point(px(6.), px(6.));
            b.size = b.size + gpui::size(px(12.), px(12.));
            cell.set(Some(cell.get().map_or(b, |c| c.union(&b))));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
