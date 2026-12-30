//! What the dialogs of a channel share: a field's label with its counter,
//! and the numbers a channel can have.

use gpui::{FontWeight, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, Text};

/// Most characters in a channel's name.
pub(super) const MAX_NAME_CHARS: usize = 100;
/// The highest user limit of a voice channel.
pub(super) const MAX_USERS: u32 = 1000;

/// The number in a limit field; an empty one is no limit.
pub(super) fn limit(text: &str, most: u32) -> Option<u32> {
    match text.trim() {
        "" => Some(0),
        text => text.parse().ok().filter(|n| *n <= most),
    }
}

/// A field's label, with how much of the most it holds.
pub(super) fn label(t: &ThemeTokens, text: Key, count: Option<(usize, usize)>) -> gpui::Div {
    let c = t.colors;
    div()
        .mb(t.space.s1)
        .flex()
        .justify_between()
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(c.text_muted)
        .child(Text::new(text).resolve().to_uppercase())
        .children(count.map(|(now, most)| {
            div()
                .font_weight(FontWeight::NORMAL)
                .when(now > most, |d| d.text_color(c.text_danger))
                .child(format!("{now}/{most}"))
        }))
}

/// The line under the name: its limit, or by how much it is over.
pub(super) fn name_hint(t: &ThemeTokens, used: usize) -> gpui::Div {
    let over = used > MAX_NAME_CHARS;
    let text = if over {
        format!("{used}/{MAX_NAME_CHARS}").into()
    } else {
        Text::new(Key::LimitLineHint)
            .arg("max", MAX_NAME_CHARS.to_string())
            .resolve()
    };
    div()
        .mt(t.space.s1)
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .when(over, |d| d.text_color(t.colors.text_danger))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_a_number_in_range() {
        for (text, want) in [
            ("", Some(0)),
            (" 12 ", Some(12)),
            ("99", Some(99)),
            ("100", None),
            ("-1", None),
            ("ten", None),
        ] {
            assert_eq!(limit(text, 99), want, "{text:?}");
        }
    }
}
