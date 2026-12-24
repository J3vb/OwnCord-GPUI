//! The square buttons of the voice panel's row 3 (UI-11).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};

/// One of row 3's square buttons.
pub(super) fn panel_button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    leave: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    owncord_ui::pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_1()
        .h(px(32.))
        .rounded(t.radius.md)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| {
            if leave {
                d.bg(c.danger_fill)
                    .text_color(c.on_fill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.danger_fill_hover))
                    .tooltip(tooltip(Text::new(label).resolve()))
            } else {
                d.bg(c.bg_input)
                    .border_1()
                    .border_color(c.border)
                    .text_color(c.interactive_normal)
            }
        })
        .child(icon(glyph).size(px(18.)))
}

/// The button that shares a screen or music: lit while that is shared,
/// dimmed until the call is held.
pub(super) fn share_button(
    (id, glyph, label): (&'static str, IconName, Key),
    (on, held): (bool, bool),
    press: super::call::Press,
    cx: &App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    panel_button(id, glyph, label, false, cx)
        .when(on, |d| {
            d.border_0()
                .bg(c.accent)
                .text_color(c.on_accent)
                .hover(move |s| s.bg(c.accent).opacity(0.9))
        })
        .map(|d| {
            // One that is on stops also while a lost call is joined again.
            if held || on {
                d.cursor_pointer()
            } else {
                d.opacity(0.4)
            }
        })
        .tooltip(tooltip(Text::new(label).resolve()))
        .on_click(move |_, window, cx| press(window, cx))
        .into_any_element()
}
