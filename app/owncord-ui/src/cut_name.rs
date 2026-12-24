//! Names that a bar has no room for: they end in "…", and hovering says the
//! whole one.

use gpui::{
    AnyView, App, FontWeight, InteractiveElement as _, ParentElement as _, Pixels, SharedString,
    Styled as _, TextRun, Window, div,
};
use gpui_kit::component::tooltip::Tooltip;

use crate::theme::Theme;

/// How wide all of `name` is at `size` and `weight`.
pub fn name_width(
    name: &SharedString,
    size: Pixels,
    weight: FontWeight,
    window: &Window,
) -> Pixels {
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: name.len(),
        font,
        color: window.text_style().color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = (window.text_system()).shape_line(name.clone(), size, &[run], None);
    line.width
}

/// A tooltip with the whole `name`, over the `hint` its place has otherwise.
pub fn name_tooltip(
    name: SharedString,
    hint: Option<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let (name, hint) = (name.clone(), hint.clone());
        Tooltip::element(move |_, cx| {
            let muted = Theme::of(cx).colors.text_muted;
            div()
                .debug_selector(|| "whole-name".into())
                .flex()
                .flex_col()
                .child(name.clone())
                .children(hint.clone().map(|h| div().text_color(muted).child(h)))
        })
        .build(window, cx)
    }
}
