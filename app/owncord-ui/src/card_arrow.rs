//! The arrow from a card or list to the button it belongs to.
//!
//! After `.vw-pop::after` in J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/{voice-widget,deck}.css`: a square of 12 px on a
//! corner, half of it behind the card.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, Point, Styled as _, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};

use crate::Theme;

/// How far the arrow comes out of the card: the space between a card and its
/// button is a little more.
pub const ARROW: Pixels = px(8.5);
/// How near its point comes to the card's corners.
const INSET: Pixels = px(18.);

/// The edge of the card the arrow comes out of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowSide {
    /// The button is above the card.
    Top,
    /// Below it.
    Bottom,
    /// To its left.
    Left,
    /// To its right.
    Right,
}

/// The card's own colours: the arrow is a piece of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowInk {
    /// What the card is filled with.
    pub fill: Hsla,
    /// Its border.
    pub line: Hsla,
}

impl ArrowInk {
    /// Of a card with the strong border.
    pub fn strong(cx: &App) -> Self {
        let c = Theme::of(cx).colors;
        Self {
            fill: c.bg_secondary,
            line: c.border_strong,
        }
    }
}

/// The three corners in `card`, the middle one towards the middle of
/// `button`.
fn corners(card: Bounds<Pixels>, button: Point<Pixels>, side: ArrowSide) -> [Point<Pixels>; 3] {
    // A card too short for both insets has the arrow near its start.
    let along = |at: Pixels, from: Pixels, to: Pixels| {
        at.clamp(from + INSET, (to - INSET).max(from + INSET))
    };
    let (x, y) = (
        along(button.x, card.left(), card.right()),
        along(button.y, card.top(), card.bottom()),
    );
    // Over the card's own line.
    let line = px(1.);
    match side {
        ArrowSide::Top | ArrowSide::Bottom => {
            let (y, tip) = match side {
                ArrowSide::Top => (card.top() + line, -ARROW),
                _ => (card.bottom() - line, ARROW),
            };
            [point(x - ARROW, y), point(x, y + tip), point(x + ARROW, y)]
        }
        ArrowSide::Left | ArrowSide::Right => {
            let (x, tip) = match side {
                ArrowSide::Left => (card.left() + line, -ARROW),
                _ => (card.right() - line, ARROW),
            };
            [point(x, y - ARROW), point(x + tip, y), point(x, y + ARROW)]
        }
    }
}

/// The arrow out of `side` of a card, to the middle of `button` as it was
/// drawn in the window. It goes last in the card's own box, which has to be
/// `relative` and must not cut off what sticks out.
pub fn card_arrow(
    button: Bounds<Pixels>,
    side: ArrowSide,
    ink: ArrowInk,
) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| {},
        move |card, (), window, _| paint(corners(card, button.center(), side), ink, window),
    )
    .absolute()
    .size_full()
    .inset_0()
}

fn paint([from, tip, to]: [Point<Pixels>; 3], ink: ArrowInk, window: &mut Window) {
    let (mut shape, mut edge) = (PathBuilder::fill(), PathBuilder::stroke(px(1.)));
    for path in [&mut shape, &mut edge] {
        path.move_to(from);
        path.line_to(tip);
        path.line_to(to);
    }
    if let (Ok(shape), Ok(edge)) = (shape.build(), edge.build()) {
        window.paint_path(shape, ink.fill);
        window.paint_path(edge, ink.line);
    }
}

/// The line around a button whose card is open, in the button's own box,
/// which has to be `relative`.
pub fn card_ring(cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "card-ring".into())
        .absolute()
        .inset_0()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(t.colors.accent)
}

/// A button whose card another view draws: the button says where it is, the
/// card whether it is open.
#[derive(Default)]
pub struct CardButton {
    /// Where it was drawn in this frame, until the arrow took it.
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
    open: bool,
}

impl CardButton {
    /// One whose card is closed.
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self::default())
    }

    /// Its card opens or closes.
    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open != open {
            self.open = open;
            cx.notify();
        }
    }

    /// Whether its card is open.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Goes last in the button's own box, which has to be `relative`: notes
    /// where that is, and rings it while the card is open.
    pub fn mark(&self, cx: &App) -> impl IntoElement + use<> {
        let at = Rc::clone(&self.at);
        div()
            .absolute()
            .inset_0()
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, (), _, _| {}).size_full())
            .when(self.open, |d| d.child(card_ring(cx)))
    }

    /// As [`card_arrow`], out of the card's lower edge to the button; nothing
    /// while the button is not on the screen.
    pub fn arrow(&self, ink: ArrowInk) -> impl IntoElement + use<> {
        let at = Rc::clone(&self.at);
        canvas(
            |_, _, _| {},
            // All buttons have been placed before anything is painted.
            move |card, (), window, _| {
                if let Some(button) = at.take() {
                    paint(
                        corners(card, button.center(), ArrowSide::Bottom),
                        ink,
                        window,
                    );
                }
            },
        )
        .absolute()
        .size_full()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    fn tip(button: (f32, f32), side: ArrowSide) -> (f32, f32) {
        let card = Bounds::new(point(px(100.), px(100.)), size(px(200.), px(80.)));
        let [from, tip, to] = corners(card, point(px(button.0), px(button.1)), side);
        assert_eq!(
            (from.x + to.x, from.y + to.y),
            match side {
                ArrowSide::Top | ArrowSide::Bottom => (tip.x * 2., from.y * 2.),
                _ => (from.x * 2., tip.y * 2.),
            },
            "it is straight"
        );
        (f32::from(tip.x), f32::from(tip.y))
    }

    #[test]
    fn the_arrow_points_at_the_middle_of_the_button() {
        assert_eq!(tip((180., 200.), ArrowSide::Bottom), (180., 187.5));
        assert_eq!(tip((180., 50.), ArrowSide::Top), (180., 92.5));
        assert_eq!(tip((50., 140.), ArrowSide::Left), (92.5, 140.));
        assert_eq!(tip((350., 140.), ArrowSide::Right), (307.5, 140.));
    }

    /// Edge case: the card was moved to stay in the window, so the button is
    /// at its corner or past it.
    #[test]
    fn the_arrow_stays_off_the_corners() {
        assert_eq!(tip((90., 200.), ArrowSide::Bottom), (118., 187.5));
        assert_eq!(tip((400., 200.), ArrowSide::Bottom), (282., 187.5));
        assert_eq!(tip((50., 60.), ArrowSide::Left), (92.5, 118.));
    }
}
