//! A small surface that a press on something opens under it.

use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, ParentElement as _, Pixels, Stateful,
    Styled as _, Window, div, px,
};
use gpui_kit::base::Popover;

use crate::pressable;
use crate::theme::Theme;

/// `face`, which shows `content` under itself while it is `open`. A press or
/// Enter on it, Escape and a press elsewhere ask for the other state with
/// `toggle`; the keys go to the surface and back.
pub fn popover<E: IntoElement>(
    id: impl Into<ElementId>,
    face: Stateful<Div>,
    open: bool,
    toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
    content: impl FnOnce(&App) -> E + 'static,
    cx: &App,
) -> AnyElement {
    const GAP: Pixels = px(6.);
    let face = pressable(face, cx).cursor_pointer();
    Popover::new(id)
        .offset(GAP)
        .open(open)
        .on_open_change(move |open, window, cx| toggle(*open, window, cx))
        .trigger_with(move |_, _, _| face.into_any_element())
        .content(move |_, _, cx| {
            let t = *Theme::of(cx);
            div()
                .px(t.space.s3)
                .py(t.space.s2)
                .rounded(t.radius.md)
                .bg(t.colors.bg_secondary)
                .border_1()
                .border_color(t.colors.border_strong)
                .shadow_lg()
                .text_size(t.text.sm)
                .text_color(t.colors.text_normal)
                .child(content(cx))
        })
        .into_any_element()
}
