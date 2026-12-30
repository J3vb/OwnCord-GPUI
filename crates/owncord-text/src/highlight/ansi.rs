//! `ansi` blocks: `ESC [ params m` sets the style of the text after it and is
//! left out, as are other control sequences. An escape that starts no whole
//! sequence stays as text.
//!
//! Ported from J3vb/OwnCord
//! `Client/src/features/messaging/content/syntaxHighlight.ts` (AGPL-3.0).

use std::borrow::Cow;

use super::{Highlighted, Token, TokenStyle};

/// The style an escape set, as its own codes: 30 to 37 and 40 to 47, or 0 for
/// the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ansi {
    /// Foreground.
    pub fg: u8,
    /// Background.
    pub bg: u8,
    /// Bold.
    pub bold: bool,
    /// Underlined.
    pub underline: bool,
}

impl Ansi {
    fn apply(&mut self, params: &str) {
        let mut parts = params.split(';');
        while let Some(part) = parts.next() {
            let Some(code) = number(part) else { continue };
            match code {
                // An extended colour: its arguments are passed over.
                38 | 48 => match parts.next() {
                    Some("5") => drop(parts.next()),
                    Some("2") => drop(parts.nth(2)),
                    Some(other) => self.set(number(other)),
                    None => {}
                },
                code => self.set(Some(code)),
            }
        }
    }

    fn set(&mut self, code: Option<u8>) {
        match code {
            Some(0) => *self = Self::default(),
            Some(1) => self.bold = true,
            Some(4) => self.underline = true,
            Some(c @ 30..=37) => self.fg = c,
            Some(c @ 40..=47) => self.bg = c,
            Some(39) => self.fg = 0,
            Some(49) => self.bg = 0,
            Some(22) => self.bold = false,
            Some(24) => self.underline = false,
            _ => {}
        }
    }
}

/// A parameter as a code; one too large to be any code is none.
fn number(part: &str) -> Option<u8> {
    if part.is_empty() {
        Some(0)
    } else {
        part.parse().ok()
    }
}

/// The parameters, final character and rest of a control sequence whose
/// escape `tail` follows.
fn sequence(tail: &str) -> Option<(&str, char, &str)> {
    let body = tail.strip_prefix('[')?;
    let after = body.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
    let params = body.get(..body.len().saturating_sub(after.len()))?;
    let mut chars = after.chars();
    let last = chars.next().filter(|c| ('@'..='~').contains(c))?;
    Some((params, last, chars.as_str()))
}

fn push(text: &mut String, tokens: &mut Vec<Token>, part: &str, style: Ansi) {
    if part.is_empty() {
        return;
    }
    let start = text.len();
    text.push_str(part);
    if style == Ansi::default() {
        return;
    }
    let style = TokenStyle::Ansi(style);
    match tokens.last_mut() {
        Some(last) if last.range.end == start && last.style == style => last.range.end = text.len(),
        _ => tokens.push(Token {
            range: start..text.len(),
            style,
        }),
    }
}

pub(super) fn highlight(code: &str) -> Highlighted<'_> {
    let mut text = String::with_capacity(code.len());
    let mut tokens = Vec::new();
    let mut style = Ansi::default();
    let mut pieces = code.split('\u{1b}');
    push(
        &mut text,
        &mut tokens,
        pieces.next().unwrap_or_default(),
        style,
    );
    for piece in pieces {
        match sequence(piece) {
            Some((params, last, rest)) => {
                if last == 'm' {
                    style.apply(params);
                }
                push(&mut text, &mut tokens, rest, style);
            }
            None => {
                push(&mut text, &mut tokens, "\u{1b}", style);
                push(&mut text, &mut tokens, piece, style);
            }
        }
    }
    Highlighted {
        text: Cow::Owned(text),
        tokens,
    }
}
