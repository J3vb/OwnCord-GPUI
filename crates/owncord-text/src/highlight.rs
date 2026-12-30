//! The colours of code: comments, strings, numbers and keywords, and the
//! added and removed lines of a diff. Not a parser. It is the current
//! client's tokenizer (J3vb/OwnCord
//! `Client/src/features/messaging/content/syntaxHighlight.ts`, AGPL-3.0), so
//! both colour the same code the same way (D-620).

use std::borrow::Cow;
use std::ops::Range;

mod ansi;
mod langs;
mod scan;

pub use ansi::Ansi;
pub use langs::Language;

/// How a run of code is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenStyle {
    /// A keyword, a tag, a variable or a key.
    Keyword,
    /// A string.
    String,
    /// A comment.
    Comment,
    /// A number.
    Number,
    /// A line a diff adds.
    Inserted,
    /// A line a diff removes.
    Deleted,
    /// The style an ANSI escape set.
    Ansi(Ansi),
}

/// A coloured part of [`Highlighted::text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Byte range in the text.
    pub range: Range<usize>,
    /// Its colour.
    pub style: TokenStyle,
}

/// Code with its colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlighted<'a> {
    /// What is drawn: the code, without its escapes when it is `ansi`.
    pub text: Cow<'a, str>,
    /// The coloured parts, in order; the rest of the text is plain.
    pub tokens: Vec<Token>,
}

/// `code` in the colours of `language`; all plain without one.
#[must_use]
pub fn highlight(code: &str, language: Option<Language>) -> Highlighted<'_> {
    match language {
        Some(Language::Ansi) => ansi::highlight(code),
        Some(language) => Highlighted {
            text: Cow::Borrowed(code),
            tokens: langs::spec(language).map_or_else(Vec::new, |spec| scan::tokens(code, spec)),
        },
        None => Highlighted {
            text: Cow::Borrowed(code),
            tokens: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coloured(code: &str, tag: &str) -> Vec<(String, TokenStyle)> {
        let out = highlight(code, Language::of_tag(tag));
        out.tokens
            .iter()
            .map(|t| (out.text[t.range.clone()].to_owned(), t.style))
            .collect()
    }

    #[test]
    fn words_strings_numbers_and_comments_get_their_own_colour() {
        use TokenStyle::{Comment, Keyword, Number, String};
        assert_eq!(
            coloured("let x = \"a\\\"b\" + 0x1F; // done", "rs"),
            [
                ("let".into(), Keyword),
                ("\"a\\\"b\"".into(), String),
                ("0x1F".into(), Number),
                ("// done".into(), Comment),
            ]
        );
    }

    #[test]
    fn an_unknown_language_stays_plain() {
        assert_eq!(Language::of_tag("brainfuck"), None);
        assert_eq!(Language::of_tag("constructor"), None);
        assert!(coloured("let x = 1", "brainfuck").is_empty());
    }

    #[test]
    fn ansi_escapes_colour_the_text_and_leave_it() {
        let out = highlight("\u{1b}[1;31mred\u{1b}[0m plain", Language::of_tag("ANSI"));
        assert_eq!(out.text, "red plain");
        assert_eq!(
            out.tokens,
            [Token {
                range: 0..3,
                style: TokenStyle::Ansi(Ansi {
                    fg: 31,
                    bg: 0,
                    bold: true,
                    underline: false
                }),
            }]
        );
    }

    #[test]
    fn hostile_input_is_scanned_once() {
        // Each of these took quadratic time with a naive scanner.
        for (piece, tag) in [
            ("${", "sh"),
            ("-", "css"),
            ("'", "yaml"),
            ("a.", "yaml"),
            ("r#", "rs"),
            ("\"\"\"", "py"),
        ] {
            let code = piece.repeat(40_000);
            let started = std::time::Instant::now();
            coloured(&code, tag);
            assert!(started.elapsed().as_secs() < 5, "{tag}: {piece}");
        }
    }
}
