//! The pieces the windows draw with.

use gpui::{AnyElement, App, IntoElement, ParentElement as _, Styled as _, div};
use owncord_ui::{Text, Theme};

/// The label over a field of a window.
pub(crate) fn field_label(label: impl Into<Text>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .mb(t.space.s1)
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(label.into().resolve())
        .into_any_element()
}
