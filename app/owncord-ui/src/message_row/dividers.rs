//! The day line and the NEW line that stand over a message.

use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use super::RowLook;
use crate::components::key_chip;
use crate::text::{Key, Text};
use crate::theme::{Theme, ThemeTokens};

/// What stands between the parts of a divider's label in the Log looks.
pub const DAY_SEPARATOR: &str = " \u{b7} ";

/// The line with a day's name that opens a day in a message list; a label
/// in a box before one line in the Log looks. A Log label may lead with a
/// word for the day ("Today \u{b7} ..."), which is drawn brighter.
pub fn day_divider(
    label: SharedString,
    look: RowLook,
    t: &ThemeTokens,
) -> impl IntoElement + use<> {
    let c = t.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.border);
    let row = div()
        .flex()
        .items_center()
        .ml(t.space.s4)
        .mr(t.layout.message_content_right);
    if look.is_log() {
        let label = label.to_uppercase();
        let (word, date) = match label.split_once(DAY_SEPARATOR) {
            Some((word, date)) => (Some(word.to_owned()), [DAY_SEPARATOR, date].concat()),
            None => (None, label),
        };
        return row
            .h(px(32.))
            .pt(px(4.))
            .gap(px(10.))
            .child(
                div()
                    .px(t.space.s2)
                    .py(px(1.))
                    .border_1()
                    .border_color(c.border_strong)
                    .rounded(t.radius.sm)
                    .bg(c.bg_secondary)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .flex()
                    .children(word.map(|w| div().text_color(c.text_normal).child(w)))
                    .child(date),
            )
            .child(line());
    }
    let row = match look {
        RowLook::Compact => row.pt(px(4.)).pb(px(6.)),
        _ => row.mt(t.layout.message_group_spacing),
    };
    row.gap(t.space.s2)
        .child(line())
        .child(
            div()
                .text_size(t.text.xs)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_muted)
                .child(label),
        )
        .child(line())
}

/// The line above the first message the reader has not seen (UI-51). The Log
/// looks say how many there are and which key marks them read.
pub fn new_divider(count: &str, look: RowLook, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let c = t.colors;
    let line = |color: Hsla| div().flex_1().h(px(1.)).bg(color);
    let row = div()
        .debug_selector(|| "new-line".into())
        .flex()
        .items_center()
        .ml(t.space.s4)
        .mr(t.layout.message_content_right);
    let mark = |fill: Hsla, ink: Hsla, text: SharedString| {
        div()
            .px(px(7.))
            .py(px(1.))
            .rounded(t.radius.sm)
            .bg(fill)
            .text_color(ink)
            .text_size(t.text.xxs)
            .font_weight(FontWeight::BOLD)
            .child(text)
    };
    let new = Text::new(Key::NewLine).resolve();
    if !look.is_log() {
        return row
            .gap(t.space.s2)
            .pt(t.space.s2)
            .child(line(c.red))
            .child(mark(c.danger_fill, c.on_fill, new))
            .child(line(c.red));
    }
    let new = SharedString::from(format!("{new}{DAY_SEPARATOR}{count}"));
    row.h(px(32.))
        .pt(px(4.))
        .gap(px(10.))
        .child(mark(c.accent, c.on_accent, new))
        .child(line(c.border_strong))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(
                    key_chip(Text::new(Key::NewLineKey).resolve(), cx)
                        .px(px(5.))
                        .py_0()
                        .border_color(c.border_control)
                        .text_size(t.text.xxs),
                )
                .child(Text::new(Key::NewLineHint).resolve()),
        )
}

/// `row` under its day divider and the NEW line, where it has them.
pub fn under_dividers(
    row: impl IntoElement,
    day: Option<SharedString>,
    new_line: Option<&str>,
    look: RowLook,
    cx: &App,
) -> AnyElement {
    if day.is_none() && new_line.is_none() {
        return row.into_any_element();
    }
    let t = Theme::of(cx);
    div()
        .children(day.map(|label| day_divider(label, look, t)))
        .children(new_line.map(|count| new_divider(count, look, cx)))
        .child(row)
        .into_any_element()
}
