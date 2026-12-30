//! Where the card goes beside what was pressed.

use gpui::{Anchor, Bounds, Pixels, Point, point, px};
use owncord_ui::ArrowSide;

use super::WIDTH;

/// Space kept to the window's edges.
pub(super) const EDGE: Pixels = px(8.);

/// Space to what the card points at; the arrow lies in it.
pub(crate) const GAP: Pixels = px(10.);

/// Where the card goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    /// The card's own corner that lies at `at`.
    pub(super) corner: Anchor,
    pub(super) at: Point<Pixels>,
}

/// Beside `anchor` in a window `width` wide: to its right when the card fits
/// there, else to its left, else on the side with more room.
pub(super) fn beside(anchor: Bounds<Pixels>, width: Pixels) -> Place {
    let fits_right = anchor.right() + GAP + WIDTH <= width - EDGE;
    let fits_left = anchor.left() - GAP - WIDTH >= EDGE;
    let roomier = width - anchor.right() >= anchor.left();
    if fits_right || (!fits_left && roomier) {
        Place {
            corner: Anchor::TopLeft,
            at: point(anchor.right() + GAP, anchor.top()),
        }
    } else {
        Place {
            corner: Anchor::TopRight,
            at: point(anchor.left() - GAP, anchor.top()),
        }
    }
}

impl Place {
    /// The edge of the card that faces what it is about.
    pub(super) fn arrow_side(self) -> ArrowSide {
        match self.corner {
            Anchor::TopLeft => ArrowSide::Left,
            _ => ArrowSide::Right,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    /// The card stands beside what it is about, never over it, unless the
    /// window is too narrow for both.
    #[test]
    fn the_card_goes_where_it_fits() {
        let row = |x: f32, w: f32| Bounds::new(point(px(x), px(40.)), size(px(w), px(30.)));
        let place = |x, w, width: f32| {
            let p = beside(row(x, w), px(width));
            (p.corner, f32::from(p.at.x))
        };
        assert_eq!(place(300., 100., 1280.), (Anchor::TopLeft, 410.));
        // The member list, at the right edge.
        assert_eq!(place(1040., 230., 1280.), (Anchor::TopRight, 1030.));
        // Neither side: the roomier one.
        assert_eq!(place(200., 50., 500.), (Anchor::TopLeft, 260.));
        assert_eq!(place(280., 50., 500.), (Anchor::TopRight, 270.));
    }
}
