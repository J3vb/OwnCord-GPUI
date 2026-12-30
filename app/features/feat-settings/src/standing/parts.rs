//! The lines and buttons the page is made of.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::Standing;

/// "Timeout Today at 9:55".
pub(super) fn headline(title: SharedString, time: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x(px(6.))
        .child(
            div()
                .text_size(t.text.sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_normal)
                .child(title),
        )
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(time),
        )
        .into_any_element()
}

/// A line under a headline; `main` is what somebody wrote.
pub(super) fn line(text: SharedString, main: bool, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(if main { t.text.sm } else { t.text.xs })
        .text_color(if main {
            t.colors.text_normal
        } else {
            t.colors.text_muted
        })
        .child(text)
        .into_any_element()
}

pub(super) fn quiet(key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .py(px(8.))
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve())
        .into_any_element()
}

pub(super) fn small_button(
    id: String,
    label: Key,
    busy: bool,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let sel = id.clone();
    div()
        .debug_selector(move || sel.clone())
        .flex_none()
        .child(
            Button::new(
                SharedString::from(id),
                ButtonKind::Secondary,
                Text::new(label),
            )
            .small()
            .disabled(busy)
            .on_click(run),
        )
        .into_any_element()
}

/// A list did not come, with a way to ask again.
pub(super) fn failed_row(
    id: &'static str,
    key: Key,
    again: fn(&mut Standing, &mut Context<Standing>),
    cx: &mut Context<Standing>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let me = cx.weak_entity();
    div()
        .py(px(8.))
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(t.text.sm)
                .text_color(t.colors.text_danger)
                .child(Text::new(key).resolve()),
        )
        .child(small_button(
            id.to_owned(),
            Key::StandRetry,
            false,
            move |_, cx| {
                me.update(cx, again).ok();
            },
        ))
        .into_any_element()
}
