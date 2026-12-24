//! A button that opens a panel of its own.

use gpui::{
    App, ElementId, IntoElement, ParentElement as _, StyleRefinement, Styled as _, Window, px,
};
use gpui_kit::component::popover::Popover;

use super::{Button, ButtonKind, KitButton};
use crate::text::Text;

impl Button {
    /// The button, as wide as its place, with `content` under its left edge
    /// while `open`. A press on it, a press beside the panel and Escape tell
    /// `on_open`; closing gives the focus back to what had it.
    pub fn with_popover<E: IntoElement>(
        self,
        open: bool,
        on_open: impl Fn(bool, &mut Window, &mut App) + 'static,
        content: impl Fn(&mut Window, &mut App) -> E + 'static,
    ) -> impl IntoElement {
        self.inside(move |button| {
            Popover::new("popover")
                .trigger(button)
                .trigger_style(StyleRefinement::default().w_full())
                .open(open)
                .on_open_change(move |open, window, cx| on_open(*open, window, cx))
                .content(move |_, window, cx| content(window, cx))
                .p(px(6.))
        })
    }
}

/// A small button that shows `face` and opens `content` under it; Escape or
/// a click outside closes it.
pub(crate) fn swatch_popover<E: IntoElement>(
    id: impl Into<ElementId>,
    face: impl IntoElement,
    label: Text,
    content: impl Fn(&App) -> E + 'static,
) -> impl IntoElement {
    let id = id.into();
    let button = KitButton::new(id.clone())
        .tooltip(label.resolve())
        .child(face);
    let button = Button::styled(button, ButtonKind::Ghost).tiny();
    button.inside(move |button| {
        Popover::new(ElementId::Name(format!("{id}-popover").into()))
            .trigger(button)
            .content(move |_, _, cx| content(cx))
    })
}
