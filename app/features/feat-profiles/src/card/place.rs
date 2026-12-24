//! Where the card goes beside what was pressed, and the arrow to it.

use gpui::{
    Anchor, Bounds, IntoElement, PathBuilder, Pixels, Point, Styled as _, canvas, point, px,
};
use owncord_ui::theme::ThemeTokens;

use super::WIDTH;

/// Space kept to the window's edges.
pub(super) const EDGE: Pixels = px(8.);

/// Space to what the card points at; the arrow lies in it.
pub(super) const GAP: Pixels = px(10.);

/// How near the arrow comes to the card's corners.
const ARROW_INSET: Pixels = px(18.);

const ARROW: Pixels = px(7.);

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

/// The arrow from the card's edge to the middle of `anchor`; it learns where
/// the card is when it is drawn.
pub(super) fn arrow(
    anchor: Bounds<Pixels>,
    place: Place,
    t: &ThemeTokens,
) -> impl IntoElement + use<> {
    let (fill, line) = (t.colors.bg_secondary, t.colors.border);
    canvas(
        |_, _, _| {},
        move |card, (), window, _| {
            let low = (card.bottom() - ARROW_INSET).max(card.top() + ARROW_INSET);
            let y = anchor.center().y.clamp(card.top() + ARROW_INSET, low);
            let (x, out) = match place.corner {
                Anchor::TopLeft => (card.left() + px(1.), -ARROW),
                _ => (card.right() - px(1.), ARROW),
            };
            let corners = [point(x, y - ARROW), point(x + out, y), point(x, y + ARROW)];
            let mut shape = PathBuilder::fill();
            let mut edge = PathBuilder::stroke(px(1.));
            for (i, corner) in corners.into_iter().enumerate() {
                if i == 0 {
                    shape.move_to(corner);
                    edge.move_to(corner);
                } else {
                    shape.line_to(corner);
                    edge.line_to(corner);
                }
            }
            if let (Ok(shape), Ok(edge)) = (shape.build(), edge.build()) {
                window.paint_path(shape, fill);
                window.paint_path(edge, line);
            }
        },
    )
    .absolute()
    .inset_0()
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
