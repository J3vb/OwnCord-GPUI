//! The name of a key in a small box.
//!
//! The looks are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/settings.css` (`.kbd`) and `deck-call.css`.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};

use crate::theme::Theme;

/// A key chip, as the title bar's Esc chip.
pub fn key_chip(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xxs)
        .text_color(c.text_muted)
        .child(text.into())
        .into_any_element()
}

/// A key in a line that says what it does: "[Esc] decline".
pub fn key_hint(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex_none()
        .px(px(4.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_control)
        .bg(c.bg_tertiary)
        .font_family(crate::fonts::MONO_FONT)
        .text_size(t.text.xs)
        .line_height(px(14.))
        .text_color(c.text_muted)
        .child(text.into())
        .into_any_element()
}
