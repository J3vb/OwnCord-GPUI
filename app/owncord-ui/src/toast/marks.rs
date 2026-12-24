//! What the stack of toasts stays clear of, and where that puts it.

use gpui::{Bounds, IntoElement, Pixels, Point, Size, Styled as _, canvas, px};

use super::{GAP, MARGIN, Toasts, WIDTH};

/// What the toasts stay clear of, as the frame being drawn told it.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Marks {
    /// The bottom bar, or the card over it.
    pub(super) bar: Option<Bounds<Pixels>>,
    /// The DM popup.
    pub(super) popup: Option<Bounds<Pixels>>,
    /// They count for the frames after this one too.
    pub(super) kept: bool,
}

/// The stack's width, and where its bottom right corner sits.
pub(super) fn place(marks: Marks, window: Size<Pixels>) -> (Pixels, Point<Pixels>) {
    let width = WIDTH.min(window.width - MARGIN * 2.).max(px(0.));
    let floor = marks.bar.map_or(window.height, |bar| bar.top());
    // Beside the DM popup, so its message box stays free; over it only when
    // the window has no room left of it.
    let right = marks
        .popup
        .map(|popup| popup.left() - GAP)
        .filter(|right| *right - width >= MARGIN)
        .unwrap_or(window.width - MARGIN);
    (width, gpui::point(right, floor - MARGIN))
}

/// Marks the element it is put in as the bottom bar, or as a card in the
/// corner over it: the toasts sit above the highest one in this frame.
pub fn above_here() -> impl IntoElement {
    mark(|marks, bounds| {
        let higher = marks.bar.filter(|bar| bar.top() <= bounds.top());
        marks.bar = Some(higher.unwrap_or(bounds));
    })
}

/// Marks the element it is put in as the DM popup: the toasts sit beside it
/// in this frame.
pub fn beside_here() -> impl IntoElement {
    mark(|marks, bounds| marks.popup = Some(bounds))
}

fn mark(set: fn(&mut Marks, Bounds<Pixels>)) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            if let Some(toasts) = Toasts::global(cx) {
                toasts.update(cx, |t, _| set(&mut t.marks, bounds));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}
