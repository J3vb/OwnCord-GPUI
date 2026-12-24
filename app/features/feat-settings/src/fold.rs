//! A line that folds out what stands under it.

use gpui::{
    Context, Div, FocusHandle, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::Theme;
use owncord_ui::kit::{IconName, icon};

/// The line `id`, with an arrow that tells whether it is `open`. The caller
/// adds its label and its `on_click`, which answers Enter and Space too: a
/// key handler beside it would close again what the key opened (G-590).
pub(crate) fn fold_line<T: 'static>(
    id: impl Into<SharedString>,
    open: bool,
    focus: &FocusHandle,
    window: &Window,
    cx: &Context<T>,
) -> Stateful<Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id: SharedString = id.into();
    let name = id.to_string();
    let arrow = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    div()
        .id(id)
        .debug_selector(move || name.clone())
        .track_focus(focus)
        .min_h(px(34.))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(gpui::transparent_black())
        .when(focus.is_focused(window), |d| d.border_color(c.focus_ring))
        .text_size(t.text.sm)
        .text_color(c.text_normal)
        .child(icon(arrow).size(px(14.)).text_color(c.text_muted))
}
