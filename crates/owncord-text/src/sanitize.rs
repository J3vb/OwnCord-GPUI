//! Plain-text sanitiser for server and peer strings (NET-6, REN-6).
//!
//! Server strings are plain text: control characters are stripped, length is
//! capped, embedded bidi controls are removed (the renderer isolates the whole
//! string instead, see [`isolate`]), and runs of zero-width characters and of
//! combining marks are capped so a flood cannot stack glyphs or hide text.
//!
//! The sanitiser is total (any input gives an output), linear in the input,
//! idempotent, and returns the input unchanged without allocating when there
//! is nothing to do.

use std::borrow::Cow;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};

/// Limits for one kind of string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlainTextLimits {
    /// Most Unicode scalar values kept; a longer string is cut and ends in
    /// `…` (which counts towards the limit). At least 1.
    pub max_chars: usize,
    /// Line breaks and tabs become spaces (names, statuses, titles).
    pub single_line: bool,
    /// Most stacking marks ([`is_stacking_mark`]) kept in a row; further ones
    /// are dropped.
    pub max_combining_run: usize,
}

impl PlainTextLimits {
    /// Display names, statuses, channel and server names: one line, 128
    /// characters, at most 2 stacking marks in a row (the server's own rule
    /// for names).
    pub const NAME: Self = Self {
        max_chars: 128,
        single_line: true,
        max_combining_run: 2,
    };

    /// Message bodies and other multi-line server text. 32,000 characters is
    /// well above the server's 4,000 per message, so stored text is never
    /// cut. 6 stacking marks in a row: a Hebrew letter can carry a shin dot, a
    /// dagesh, a vowel, a meteg and an accent.
    pub const TEXT: Self = Self {
        max_chars: 32_000,
        single_line: false,
        max_combining_run: 6,
    };

    /// Error and notice text the protocol defines as user-visible (section
    /// 6.2): one line, 512 characters.
    pub const NOTICE: Self = Self {
        max_chars: 512,
        single_line: true,
        max_combining_run: 2,
    };
}

/// The ellipsis that ends a cut string.
pub const ELLIPSIS: char = '\u{2026}';

/// First Strong Isolate: opens a direction-isolated span.
pub const FSI: char = '\u{2068}';
/// Pop Directional Isolate: closes the span opened by [`FSI`].
pub const PDI: char = '\u{2069}';

/// The characters that set the direction of the text after them, up to one
/// that ends it: embeddings, overrides and isolates. The marks LRM, RLM and
/// ALM are not among them: each is a letter that does not show, which orders
/// the punctuation beside it and cannot turn letters around.
pub fn is_direction_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Bidi formatting characters that change the direction of text around them.
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}') || is_direction_control(c)
}

/// Invisible characters that take no width: kept singly (a zero-width
/// joiner inside an emoji sequence is legitimate), never in runs.
pub fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{180E}' | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'
    )
}

/// Characters that a text system skips, so that a mark after one still stands
/// on the letter before it. The marks among them, such as the variation
/// selectors, are not in here: [`is_stacking_mark`] has them.
fn draws_nothing(c: char) -> bool {
    is_zero_width(c)
        || is_bidi_control(c)
        || matches!(
            c,
            '\u{AD}' | '\u{2065}' | '\u{206A}'..='\u{206F}' | '\u{FFF0}'..='\u{FFFB}'
                | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

/// Whether `c` is a mark drawn over, under or around the letter before it, on
/// no width of its own (Unicode's Mn and Me), as the server counts them. The
/// vowel signs that take a place of their own (Burmese, Hindi, Khmer) are not
/// among them: ordinary words have several in a row.
pub fn is_stacking_mark(c: char) -> bool {
    matches!(
        c.general_category(),
        GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
    )
}

/// Characters that are no control or format character and still draw as
/// nothing, or as an empty letter: the ones the server refuses in names,
/// variation selectors and the blank braille pattern.
fn is_blank_filler(c: char) -> bool {
    matches!(
        c,
        '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{180B}'..='\u{180F}' | '\u{2800}' | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FFA0}' | '\u{E0100}'..='\u{E01EF}'
    )
}

/// Whether `s` shows nothing: only whitespace, zero-width characters and
/// blank fillers. [`sanitize_plain`] keeps one zero-width character in a row
/// (emoji ZWJ sequences need U+200D), so text made of them alone is checked
/// here.
pub fn is_blank(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_whitespace() || is_zero_width(c) || is_blank_filler(c))
}

/// What happens to one character.
enum Action {
    Keep,
    Drop,
    Replace(char),
}

fn classify(c: char, single_line: bool) -> Action {
    match c {
        '\n' if single_line => Action::Replace(' '),
        '\n' => Action::Keep,
        '\t' => Action::Replace(' '),
        '\r' => Action::Drop,
        '\u{2028}' | '\u{2029}' if single_line => Action::Replace(' '),
        '\u{2028}' | '\u{2029}' => Action::Replace('\n'),
        c if c.is_control() => Action::Drop,
        c if is_bidi_control(c) => Action::Drop,
        _ => Action::Keep,
    }
}

/// Sanitises `input` for display as plain text under `limits`.
pub fn sanitize_plain(input: &str, limits: PlainTextLimits) -> Cow<'_, str> {
    let max_chars = limits.max_chars.max(1);
    let mut out: Option<String> = None;
    let mut kept = 0_usize;
    let mut zero_width_run = 0_usize;
    let mut combining_run = 0_usize;

    for (at, c) in input.char_indices() {
        let mapped = match classify(c, limits.single_line) {
            Action::Keep => Some(c),
            Action::Drop => None,
            Action::Replace(r) => Some(r),
        };
        // Run caps count what is emitted: a dropped character changes no
        // counter, so the output is the same when sanitised again.
        let mapped = mapped.filter(|&m| {
            if is_zero_width(m) {
                if zero_width_run >= 1 {
                    return false;
                }
                // The marks after it still stand on the same letter.
                zero_width_run = 1;
            } else if is_stacking_mark(m) {
                if combining_run >= limits.max_combining_run {
                    return false;
                }
                combining_run = combining_run.saturating_add(1);
                zero_width_run = 0;
            } else {
                zero_width_run = 0;
                if !draws_nothing(m) {
                    combining_run = 0;
                }
            }
            true
        });
        let Some(m) = mapped else {
            owned(&mut out, input, at);
            continue;
        };
        if kept == max_chars {
            // Over the limit: cut, replacing the last kept char with `…`.
            let buf = owned(&mut out, input, at);
            buf.pop();
            buf.push(ELLIPSIS);
            return Cow::Owned(std::mem::take(buf));
        }
        if m != c {
            owned(&mut out, input, at).push(m);
        } else if let Some(buf) = out.as_mut() {
            buf.push(m);
        }
        kept = kept.saturating_add(1);
    }
    match out {
        Some(s) => Cow::Owned(s),
        None => Cow::Borrowed(input),
    }
}

/// Appends `text`, a part of a message, to `out` as messages show it: a
/// direction is not forced on it ([`is_direction_control`]), and a letter has
/// no more marks than [`PlainTextLimits::TEXT`] allows. Everything else stays,
/// LRM, RLM, ALM and joiners too: right-to-left scripts and emoji need them.
/// `marks` counts the marks on the last letter, for text that comes in parts.
pub(crate) fn push_message_text(out: &mut String, text: &str, marks: &mut usize) {
    for c in text.chars() {
        if is_direction_control(c) {
            continue;
        }
        if is_stacking_mark(c) {
            if *marks >= PlainTextLimits::TEXT.max_combining_run {
                continue;
            }
            *marks = marks.saturating_add(1);
        } else if !draws_nothing(c) {
            *marks = 0;
        }
        out.push(c);
    }
}

/// The output buffer, created from the unchanged prefix `input[..at]` the
/// first time the output differs from the input.
fn owned<'a>(out: &'a mut Option<String>, input: &str, at: usize) -> &'a mut String {
    out.get_or_insert_with(|| {
        let mut s = String::with_capacity(input.len());
        s.push_str(input.get(..at).unwrap_or_default());
        s
    })
}

/// Whether `c` is a letter of a script written from right to left.
fn is_right_to_left(c: char) -> bool {
    matches!(
        c,
        '\u{590}'..='\u{8FF}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// Already sanitised text to put inside other text: a right-to-left one is
/// wrapped in a direction isolate (FSI ... PDI), so it cannot reorder the
/// text around it (REN-6).
pub fn isolate(sanitised: &str) -> Cow<'_, str> {
    if !sanitised.contains(is_right_to_left) {
        return Cow::Borrowed(sanitised);
    }
    let mut s = String::with_capacity(sanitised.len().saturating_add(6));
    s.push(FSI);
    s.push_str(sanitised);
    s.push(PDI);
    Cow::Owned(s)
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::*;

    const LONG: PlainTextLimits = PlainTextLimits::TEXT;

    #[test]
    fn clean_text_is_borrowed() {
        for s in ["hello", "héllo wörld", "日本語", "a\nb", "👩\u{200D}💻"] {
            assert!(matches!(sanitize_plain(s, LONG), Cow::Borrowed(_)), "{s}");
        }
    }

    #[test]
    fn words_with_several_vowel_signs_in_a_row_stay_whole() {
        for word in ["စကားပြော", "ကျော်", "बड़ों", "ស៊ាំ", "မြန်မာ", "ภาษาไทยที่นี่"]
        {
            assert_eq!(sanitize_plain(word, PlainTextLimits::NAME), word);
        }
        let stacked = "e\u{301}\u{302}\u{303}";
        let kept = sanitize_plain(stacked, PlainTextLimits::NAME);
        assert_eq!(kept, "e\u{301}\u{302}");
    }

    #[test]
    fn text_of_only_zero_width_characters_is_blank_and_joiners_stay() {
        for s in [
            "",
            "  ",
            "\u{200B}",
            " \u{200C}\u{200D} ",
            "\u{2060}\u{FEFF}\t",
        ] {
            assert!(is_blank(&sanitize_plain(s, LONG)), "{s:?}");
        }
        for s in [
            "\u{3164}",
            "\u{2800}\u{FFA0} ",
            "\u{FE0F}",
            "\u{115F}\u{1160}",
        ] {
            assert!(is_blank(&sanitize_plain(s, LONG)), "{s:?}");
        }
        for s in ["a", "\u{200B}a", "👩\u{200D}💻", "❤\u{FE0F}"] {
            assert!(!is_blank(&sanitize_plain(s, LONG)), "{s:?}");
        }
        assert_eq!(sanitize_plain("👩\u{200D}💻", LONG), "👩\u{200D}💻");
    }

    #[test]
    fn controls_and_bidi_are_removed() {
        assert_eq!(sanitize_plain("a\u{0}b\u{7}c\u{9b}d", LONG), "abcd");
        assert_eq!(sanitize_plain("evil\u{202E}txt.exe", LONG), "eviltxt.exe");
        assert_eq!(sanitize_plain("x\u{2066}y\u{2069}", LONG), "xy");
        assert_eq!(sanitize_plain("a\r\nb", LONG), "a\nb");
    }

    #[test]
    fn single_line_flattens_breaks() {
        assert_eq!(
            sanitize_plain("a\nb\tc\u{2028}d", PlainTextLimits::NAME),
            "a b c d"
        );
        assert_eq!(sanitize_plain("a\u{2029}b", LONG), "a\nb");
    }

    #[test]
    fn floods_are_capped() {
        let zalgo = format!("a{}b", "\u{0301}".repeat(50));
        assert_eq!(
            sanitize_plain(&zalgo, PlainTextLimits::NAME),
            "a\u{0301}\u{0301}b"
        );
        let joined = format!("a{}b", "\u{0301}\u{200D}".repeat(50));
        assert_eq!(
            sanitize_plain(&joined, PlainTextLimits::NAME),
            "a\u{0301}\u{200D}\u{0301}\u{200D}b"
        );
        let hidden = format!("a{}b", "\u{200B}".repeat(30));
        assert_eq!(sanitize_plain(&hidden, LONG), "a\u{200B}b");
    }

    /// Edge case: text systems skip all of these, so no mark after one gets a
    /// letter of its own. Unicode lists them; a Hangul filler is an empty
    /// letter to the text systems.
    #[test]
    fn a_character_that_draws_nothing_starts_no_new_pile() {
        let skipped = Regex::new(r"^\p{Default_Ignorable_Code_Point}").unwrap();
        let mut seen = 0;
        for c in ('\0'..=char::MAX).filter(|c| skipped.is_match(c.encode_utf8(&mut [0; 4]))) {
            if is_stacking_mark(c) || matches!(c, '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}')
            {
                continue;
            }
            seen += 1;
            let marks = |s: &str| s.chars().filter(|c| *c == '\u{0301}').count();
            let pile = format!("a{}", format!("\u{0301}\u{0301}{c}").repeat(20));
            assert_eq!(
                marks(&sanitize_plain(&pile, PlainTextLimits::NAME)),
                2,
                "{c:?}"
            );
            let mut out = String::new();
            push_message_text(&mut out, &pile, &mut 0);
            assert_eq!(marks(&out), 6, "{c:?}");
        }
        assert!(seen > 3_000, "{seen}");
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        let limits = PlainTextLimits {
            max_chars: 5,
            single_line: true,
            max_combining_run: 2,
        };
        assert_eq!(sanitize_plain("abcdefgh", limits), "abcd…");
        assert_eq!(sanitize_plain("abcde", limits), "abcde");
        assert_eq!(sanitize_plain("abcde\u{0}", limits), "abcde");
        assert_eq!(sanitize_plain("日本語日本語", limits), "日本語日…");
    }

    #[test]
    fn isolate_wraps() {
        assert_eq!(isolate("Zoë 日本"), "Zoë 日本");
        for s in ["דנה", "a سلام"] {
            assert_eq!(isolate(s), format!("\u{2068}{s}\u{2069}"));
        }
    }
}
