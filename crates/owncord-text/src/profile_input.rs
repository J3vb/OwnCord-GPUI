//! Checks for the "Edit profile" fields before anything is sent: the client
//! half of the server's rules (PATCH `/api/v1/users/me`, api.md), kept to
//! the cheap ones. The server stays the authority; this stops a request it
//! would refuse and tells the user which field is wrong.
//!
//! Ported from `Client/src/lib/text/nameLimits.ts` and
//! `Client/src/features/settings/AccountProfile.ts` in J3vb/OwnCord.
//! Each check returns the text as it is to be sent, so what is checked is
//! what is sent.

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};

use crate::{is_bidi_control, is_stacking_mark, is_zero_width};

/// Most characters in a display name, counted after runs of spaces collapse.
pub const MAX_DISPLAY_NAME_CHARS: usize = 32;

/// Most characters in the about text.
pub const MAX_ABOUT_CHARS: usize = 300;

/// Most stacking marks the server accepts in a row.
const MAX_COMBINING_RUN: usize = 2;

/// The zero-width joiner.
const ZWJ: char = '\u{200D}';

/// Why a display name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DisplayNameError {
    /// Longer than [`MAX_DISPLAY_NAME_CHARS`].
    #[error("a display name is at most {MAX_DISPLAY_NAME_CHARS} characters")]
    TooLong,
    /// A control character, a bidi override or a zero-width character.
    #[error("a display name cannot hold control or invisible characters")]
    ForbiddenChar,
    /// More than two combining marks in a row.
    #[error("a display name cannot stack more than two combining marks")]
    TooManyMarks,
}

/// Why the about text was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AboutError {
    /// Longer than [`MAX_ABOUT_CHARS`].
    #[error("the about text is at most {MAX_ABOUT_CHARS} characters")]
    TooLong,
}

/// Why a banner colour was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BannerColorError {
    /// Not `#rgb` or `#rrggbb`.
    #[error("a banner colour is #rgb or #rrggbb")]
    Malformed,
}

/// A display name as sent: runs of Unicode spaces (tabs and line breaks
/// included) become one space and the ends are trimmed. The empty string is
/// valid: it clears the name.
///
/// # Errors
///
/// [`DisplayNameError`] for the first rule broken.
pub fn check_display_name(input: &str) -> Result<String, DisplayNameError> {
    let mut out = String::with_capacity(input.len());
    let mut pending_space = false;
    let mut marks = 0usize;
    let mut chars = 0usize;
    let mut rest = input.chars();
    while let Some(c) = rest.next() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        let joins = c == ZWJ && !pending_space && joins_symbols(&out, rest.as_str());
        if c.is_control() || is_bidi_control(c) || (is_zero_width(c) && !joins) {
            return Err(DisplayNameError::ForbiddenChar);
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
            chars = chars.saturating_add(1);
            marks = 0;
        }
        pending_space = false;
        if is_stacking_mark(c) {
            marks = marks.saturating_add(1);
            if marks > MAX_COMBINING_RUN {
                return Err(DisplayNameError::TooManyMarks);
            }
        } else {
            marks = 0;
        }
        out.push(c);
        chars = chars.saturating_add(1);
    }
    if chars > MAX_DISPLAY_NAME_CHARS {
        return Err(DisplayNameError::TooLong);
    }
    Ok(out)
}

/// Whether a joiner between `before` and `after` makes one emoji of two
/// (a person and a laptop), as the server's `zwjJoinsSymbols` has it.
fn joins_symbols(before: &str, after: &str) -> bool {
    let is_symbol = |c: char| {
        matches!(
            c.general_category(),
            GeneralCategory::OtherSymbol | GeneralCategory::ModifierSymbol
        )
    };
    let left = (before.chars().rev()).find(|c| !matches!(c, '\u{FE0E}' | '\u{FE0F}'));
    left.is_some_and(is_symbol) && after.chars().next().is_some_and(is_symbol)
}

/// The about text as sent: trimmed, line breaks kept. The empty string is
/// valid: it clears the text.
///
/// # Errors
///
/// [`AboutError::TooLong`] past [`MAX_ABOUT_CHARS`] characters.
pub fn check_about(input: &str) -> Result<String, AboutError> {
    let text = input.trim();
    if text.chars().count() > MAX_ABOUT_CHARS {
        return Err(AboutError::TooLong);
    }
    Ok(text.to_owned())
}

/// A banner colour as sent: `#rgb` or `#rrggbb`, lower-cased. The empty
/// string is valid: it clears the colour.
///
/// # Errors
///
/// [`BannerColorError::Malformed`].
pub fn check_banner_color(input: &str) -> Result<String, BannerColorError> {
    let text = input.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    let digits = text.strip_prefix('#').ok_or(BannerColorError::Malformed)?;
    if matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(text.to_ascii_lowercase())
    } else {
        Err(BannerColorError::Malformed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_collapse_trim_and_count_after_collapsing() {
        assert_eq!(check_display_name("  Ann \t  Lee\n"), Ok("Ann Lee".into()));
        assert_eq!(check_display_name("   "), Ok(String::new()));
        assert_eq!(check_display_name(""), Ok(String::new()));
        let long = format!("a{}b", " ".repeat(40));
        assert_eq!(check_display_name(&long), Ok("a b".into()));
        assert_eq!(check_display_name(&"x".repeat(32)), Ok("x".repeat(32)));
        assert_eq!(
            check_display_name(&"x".repeat(33)),
            Err(DisplayNameError::TooLong)
        );
        // Characters, not bytes.
        assert!(check_display_name(&"é".repeat(32)).is_ok());
    }

    #[test]
    fn display_names_refuse_hidden_characters() {
        for bad in [
            "a\u{0}b",
            "a\u{7f}b",
            "a\u{202e}b",
            "a\u{200b}b",
            "a\u{2066}b",
            "a\u{200d}b",
            "👩\u{200d}",
            "👩 \u{200d}💻",
        ] {
            assert_eq!(
                check_display_name(bad),
                Err(DisplayNameError::ForbiddenChar),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn display_names_take_joined_emoji_and_every_script() {
        for name in [
            "👩\u{200d}💻 Kim",
            "👩🏽\u{200d}🚀",
            "🏳\u{fe0f}\u{200d}🌈",
            "ကျော်",
            "बड़ों",
        ] {
            assert_eq!(check_display_name(name), Ok(name.into()));
        }
    }

    #[test]
    fn display_names_cap_combining_runs_at_two() {
        assert!(check_display_name("e\u{301}\u{302}").is_ok());
        assert_eq!(
            check_display_name("e\u{301}\u{302}\u{303}"),
            Err(DisplayNameError::TooManyMarks)
        );
        // A Burmese syllable of three marks, two of them beside the letter.
        assert!(check_display_name("\u{1010}\u{1031}\u{102c}\u{103a}").is_ok());
        // A base character between the marks resets the run.
        assert!(check_display_name("e\u{301}\u{302}e\u{301}\u{302}").is_ok());
    }

    #[test]
    fn about_is_trimmed_and_capped_in_characters() {
        assert_eq!(check_about("  hi\nthere \n"), Ok("hi\nthere".into()));
        assert_eq!(check_about(""), Ok(String::new()));
        assert!(check_about(&"é".repeat(300)).is_ok());
        assert_eq!(check_about(&"é".repeat(301)), Err(AboutError::TooLong));
    }

    #[test]
    fn banner_colours_are_short_or_long_hex_lower_cased() {
        assert_eq!(check_banner_color("#5865F2"), Ok("#5865f2".into()));
        assert_eq!(check_banner_color("#ABC"), Ok("#abc".into()));
        assert_eq!(check_banner_color(""), Ok(String::new()));
        for bad in [
            "5865f2", "#58", "#5865", "#5865f", "#5865f2a", "#ggg", "#12 456", "red",
        ] {
            assert_eq!(
                check_banner_color(bad),
                Err(BannerColorError::Malformed),
                "{bad:?}"
            );
        }
    }
}
