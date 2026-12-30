//! The bar of a list that is longer than its room (design UI-176): always
//! there, thin, and out of the way of what is in the list.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Div, ElementId, InteractiveElement as _, IntoElement, Overflow, ParentElement as _,
    Pixels, PointRefinement, Refineable, RenderOnce, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div, px,
};
use gpui_kit::component::scroll::{
    Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode, ScrollbarThumbStyle,
};

/// The space between a bar and the edge of its list.
const INSET: Pixels = px(3.);
/// The shortest bar, so it can still be taken hold of.
const SHORTEST: Pixels = px(32.);

/// How wide a bar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// The chat, a page or a dialog.
    Page,
    /// A side list, a menu or a small box.
    List,
}

impl Bar {
    fn width(self) -> Pixels {
        match self {
            Self::Page => px(8.),
            Self::List => px(6.),
        }
    }
}

/// The bar of `scroll`, to put over it: a child of the box around the list.
pub fn scroll_bar<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    scroll: &H,
    bar: Bar,
) -> Div {
    let width = bar.width();
    div().absolute().inset_0().child(
        Scrollbar::vertical(scroll)
            .id(id)
            .axis(ScrollbarAxis::Vertical)
            .mode(ScrollbarMode::Always)
            .viewport_from_layout()
            .styles(|s| {
                let thumb = |t: ScrollbarThumbStyle| {
                    (t.width(width).inset(INSET).radius(width / 2.)).min_length(SHORTEST)
                };
                s.track(|t| t.width(width + INSET))
                    .thumb(thumb)
                    .thumb_hover(thumb)
                    .thumb_active(thumb)
            }),
    )
}

/// Tab brings what it moves to into view in the list in `around`.
fn follow_tab<H: ScrollbarHandle + Clone>(around: Div, scroll: &H) -> Div {
    Scrollbar::bind_scroll_parent(around, Rc::new(scroll.clone()), ScrollbarAxis::Vertical)
}

/// A virtual list with its bar, as large as the room it gets.
pub fn barred_list<L, H>(rows: L, state: &H, bar: Bar) -> Div
where
    L: Styled + IntoElement,
    H: ScrollbarHandle + Clone,
{
    follow_tab(div(), state)
        .relative()
        .size_full()
        .child(rows.size_full())
        .child(scroll_bar("list-bar", state, bar))
}

/// Like [`barred_list`], for a list that is as tall as its rows
/// (`ListSizingBehavior::Infer`) until its parent runs out of room.
pub fn barred_fitting_list<L, H>(rows: L, state: &H, bar: Bar) -> Div
where
    L: Styled + IntoElement,
    H: ScrollbarHandle + Clone,
{
    follow_tab(div(), state)
        .relative()
        .min_h_0()
        .flex()
        .flex_col()
        .child(rows.min_h_0())
        .child(scroll_bar("list-bar", state, bar))
}

/// A scrolling box with its bar.
#[derive(IntoElement)]
pub struct Barred {
    list: Stateful<Div>,
    scroll: Option<ScrollHandle>,
    bar: Bar,
}

/// Gives a scrolling box its bar; the last call on the box.
pub trait WithBar {
    /// The box keeps its own place.
    fn with_bar(self, bar: Bar) -> Barred;
    /// The box is at the place of `scroll`.
    fn with_bar_of(self, scroll: &ScrollHandle, bar: Bar) -> Barred;
}

impl WithBar for Stateful<Div> {
    fn with_bar(self, bar: Bar) -> Barred {
        Barred {
            list: self,
            scroll: None,
            bar,
        }
    }

    fn with_bar_of(self, scroll: &ScrollHandle, bar: Bar) -> Barred {
        Barred {
            list: self,
            scroll: Some(scroll.clone()),
            bar,
        }
    }
}

impl RenderOnce for Barred {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut list = self.list;
        let id = (list.interactivity().element_id.clone())
            .unwrap_or_else(|| ElementId::Name("list".into()));
        let scroll = self.scroll.unwrap_or_else(|| {
            let key = ElementId::from((id.clone(), "scroll"));
            let own = window.use_keyed_state(key, cx, |_, _| ScrollHandle::new());
            own.read(cx).clone()
        });
        // The box around it takes its place in the layout, and the list
        // fills that box.
        let s = list.style();
        let mut outer = StyleRefinement {
            position: s.position.take(),
            inset: std::mem::take(&mut s.inset),
            margin: std::mem::take(&mut s.margin),
            size: std::mem::take(&mut s.size),
            min_size: std::mem::take(&mut s.min_size),
            max_size: std::mem::take(&mut s.max_size),
            flex_grow: s.flex_grow.take(),
            flex_shrink: s.flex_shrink.take(),
            flex_basis: s.flex_basis.take(),
            align_self: s.align_self.take(),
            // Drawn around the box, which cuts what sticks out of it.
            box_shadow: s.box_shadow.take(),
            corner_radii: s.corner_radii.clone(),
            ..Default::default()
        };
        outer.overflow = PointRefinement {
            x: None,
            y: Some(Overflow::Hidden),
        };
        let placed = outer.position.is_some();
        let mut around = follow_tab(div(), &scroll).flex().flex_col();
        Refineable::refine(around.style(), &outer);
        around
            .when(!placed, |d| d.relative())
            .child(
                (list.flex_grow(1.).flex_shrink(1.).min_h_0())
                    .overflow_y_scroll()
                    .track_scroll(&scroll),
            )
            .child(scroll_bar((id, "bar"), &scroll, self.bar))
    }
}
