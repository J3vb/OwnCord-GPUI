//! Coloured code. [`colored_code`] is the one place that turns code into
//! coloured pieces, with the colours of the current client (`.tok-*` and
//! `.ansi-*` in J3vb/OwnCord `Client/src/styles/app/messages.css`,
//! AGPL-3.0). Code that was tokenized before, off the UI thread, gets the
//! same colours from [`code_highlights`]; [`selectable_code`] draws it as
//! text the mouse can select.

use std::ops::Range;

use gpui::{
    App, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, IntoElement, SharedString,
    StyledText, UnderlineStyle, px, rgb,
};
use owncord_text::highlight::{Ansi, Language, Token, TokenStyle, highlight};

use crate::rich_text::BLOCK_ORDERS;
use crate::selectable::Selectable;
use crate::theme::{Colors, Theme};

/// The most texts [`selectable_code`] numbers after one message's body.
const PARTS: u64 = 64;

/// Code ready to draw: hand both to `StyledText`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColoredCode {
    /// What is drawn: the code, without its escapes when it is `ansi`.
    pub text: SharedString,
    /// The coloured pieces, in order; the rest takes the text's own colour.
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
}

/// `code` in the colours of `language`; plain without one.
#[must_use]
pub fn colored_code(code: &str, language: Option<Language>, colors: &Colors) -> ColoredCode {
    let out = highlight(code, language);
    let highlights = code_highlights(&out.tokens, colors);
    ColoredCode {
        text: out.text.into_owned().into(),
        highlights,
    }
}

/// The colours of `tokens`.
#[must_use]
pub fn code_highlights(tokens: &[Token], colors: &Colors) -> Vec<(Range<usize>, HighlightStyle)> {
    tokens
        .iter()
        .map(|t| (t.range.clone(), style(t.style, colors)))
        .collect()
}

/// `code` with `tokens` in their colours, as a part of what the mouse can
/// select. `place` is its message's place among the window's selectable
/// texts, as its body has it, and `part` numbers the texts after the body.
pub fn selectable_code(
    id: impl Into<ElementId>,
    (place, part): (u64, usize),
    code: SharedString,
    tokens: &[Token],
    cx: &App,
) -> impl IntoElement {
    let colors = Theme::of(cx).colors;
    let drawn = StyledText::new(code.clone()).with_highlights(code_highlights(tokens, &colors));
    let layout = drawn.layout().clone();
    let part = u64::try_from(part).map_or(PARTS - 1, |p| p.min(PARTS - 1));
    let order = place
        .saturating_mul(BLOCK_ORDERS)
        .saturating_add(BLOCK_ORDERS - PARTS + part);
    Selectable::new(id, order, code, layout, colors.selection(), drawn)
}

fn style(token: TokenStyle, c: &Colors) -> HighlightStyle {
    let color = |color: Hsla| HighlightStyle {
        color: Some(color),
        ..HighlightStyle::default()
    };
    match token {
        TokenStyle::Keyword => color(c.text_link),
        TokenStyle::String | TokenStyle::Inserted => color(c.green),
        TokenStyle::Number => color(c.yellow),
        TokenStyle::Deleted => color(c.red),
        TokenStyle::Comment => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..color(c.text_micro)
        },
        TokenStyle::Ansi(a) => ansi(a, c.is_light()),
    }
}

/// An `ansi` run: the author picked these colours, so they are the same in
/// every theme, but for the two that vanish on a pale block.
fn ansi(a: Ansi, light: bool) -> HighlightStyle {
    let fg = match a.fg {
        30 => Some(0x4f545c),
        31 => Some(0x00dc_322f),
        32 => Some(0x0085_9900),
        33 if light => Some(0x008a_6a00),
        33 => Some(0x00b5_8900),
        34 => Some(0x0026_8bd2),
        35 => Some(0x00d3_3682),
        36 => Some(0x002a_a198),
        37 if light => Some(0x0058_6e75),
        37 => Some(0x00ff_ffff),
        // A background alone gets text that reads on it.
        _ => match a.bg {
            46 | 47 => Some(0x0000_2b36),
            40..=45 => Some(0x00fd_f6e3),
            _ => None,
        },
    };
    let bg = match a.bg {
        40 => Some(0x0000_2b36),
        41 => Some(0x00cb_4b16),
        42 => Some(0x0058_6e75),
        43 => Some(0x0065_7b83),
        44 => Some(0x0083_9496),
        45 => Some(0x006c_71c4),
        46 => Some(0x0093_a1a1),
        47 => Some(0x00fd_f6e3),
        _ => None,
    };
    let colour = |hex: u32| Hsla::from(rgb(hex));
    HighlightStyle {
        color: fg.map(colour),
        background_color: bg.map(colour),
        font_weight: a.bold.then_some(FontWeight::BOLD),
        underline: a.underline.then(|| UnderlineStyle {
            thickness: px(1.),
            ..UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeTokens;

    #[test]
    fn each_kind_of_token_has_its_colour() {
        let colors = ThemeTokens::for_setting("dark", true).colors;
        let out = colored_code("const a = \"b\" // c", Language::of_tag("js"), &colors);
        assert_eq!(out.text, "const a = \"b\" // c");
        let found: Vec<_> = out.highlights.iter().map(|(_, s)| s.color).collect();
        assert_eq!(
            found,
            [
                Some(colors.text_link),
                Some(colors.green),
                Some(colors.text_micro)
            ]
        );
        assert_eq!(out.highlights[2].1.font_style, Some(FontStyle::Italic));
    }

    #[test]
    fn ansi_colours_the_text_and_drops_the_escapes() {
        let colors = ThemeTokens::for_setting("dark", true).colors;
        let out = colored_code("\u{1b}[47;4mon white", Language::of_tag("ansi"), &colors);
        assert_eq!(out.text, "on white");
        let (range, style) = &out.highlights[0];
        assert_eq!(*range, 0..8);
        assert_eq!(style.background_color, Some(rgb(0x00fd_f6e3).into()));
        assert_eq!(style.color, Some(rgb(0x0000_2b36).into()));
        assert!(style.underline.is_some());
    }
}
