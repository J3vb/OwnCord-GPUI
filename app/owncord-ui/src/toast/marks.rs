//! What the stack of toasts stays clear of, and where that puts it, as the
//! current client places it (J3vb/OwnCord `Client/src/styles/app/overlays.css`
//! `.toast-container`).

use gpui::{Bounds, IntoElement, Pixels, Point, Size, Styled as _, canvas, px};

use super::{GAP, MARGIN, Toasts, WIDTH};

/// The width of the sidebar the current client keeps clear of where there is
/// no composer.
const SIDEBAR: Pixels = px(260.);

/// What the toasts stay clear of, as the frame being drawn told it.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Marks {
    /// The bottom bar, or the card over it.
    pub(super) bar: Option<Bounds<Pixels>>,
    /// The DM popup.
    pub(super) popup: Option<Bounds<Pixels>>,
    /// The box of the message being written.
    pub(super) composer: Option<Bounds<Pixels>>,
    /// A dialog or the settings lie over the composer.
    pub(super) covered: bool,
    /// They count for the frames after this one too.
    pub(super) kept: bool,
}

/// The stack's width, and where the middle of its bottom edge sits.
pub(super) fn place(marks: Marks, window: Size<Pixels>) -> (Pixels, Point<Pixels>) {
    let fit = |room: Pixels| WIDTH.min(room - MARGIN * 2.).max(px(0.));
    if marks.covered {
        let width = fit(window.width);
        return (
            width,
            gpui::point(window.width / 2., window.height - MARGIN),
        );
    }
    let bar = marks.bar.map_or(window.height, |bar| bar.top());
    let (width, mut middle, floor) = match (marks.composer, marks.bar) {
        (Some(c), _) => (fit(c.size.width), c.center().x, c.top().min(bar)),
        (None, Some(_)) => {
            let column = window.width - SIDEBAR;
            (fit(column), SIDEBAR + column / 2., bar)
        }
        (None, None) => (fit(window.width), window.width / 2., bar),
    };
    // Beside the DM popup, so its message box stays free; over it only when
    // the window has no room left of it.
    if let Some(popup) = marks.popup {
        let right = popup.left() - GAP;
        if middle + width / 2. > right && right - width >= MARGIN {
            middle = right - width / 2.;
        }
    }
    (width, gpui::point(middle, floor - GAP))
}

/// Marks the element it is put in as the box of the message being written:
/// the toasts stand over it, centred on it.
pub fn over_here() -> impl IntoElement {
    mark(|marks, bounds| marks.composer = Some(bounds))
}

/// Marks the frame as one where a dialog or the settings hide the composer:
/// the toasts sit at the bottom of the window.
pub fn under_dialog() -> impl IntoElement {
    mark(|marks, _| marks.covered = true)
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
