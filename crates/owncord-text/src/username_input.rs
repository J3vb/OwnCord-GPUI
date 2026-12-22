//! The check of a new account's name before a registration is sent: the
//! client half of the server's rules (`auth.ValidateNewUsername`), kept to
//! the cheap and exact ones. The server stays the authority. Signing in and
//! recovery never use it: accounts older than the rules keep working.
//!
//! Ported from `Client/src/lib/text/nameLimits.ts` in J3vb/OwnCord.

use std::sync::LazyLock;

use regex::Regex;

/// Fewest characters in a new username.
pub const MIN_USERNAME_CHARS: usize = 2;
/// Most characters in a new username.
pub const MAX_USERNAME_CHARS: usize = 32;
/// Most combining marks in a row.
pub const MAX_USERNAME_MARKS: usize = 2;

const RESERVED: [&str; 2] = ["everyone", "here"];

/// Why a new username was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UsernameError {
    /// Shorter than [`MIN_USERNAME_CHARS`].
    #[error("a username is at least {MIN_USERNAME_CHARS} characters")]
    TooShort,
    /// Longer than [`MAX_USERNAME_CHARS`].
    #[error("a username is at most {MAX_USERNAME_CHARS} characters")]
    TooLong,
    /// A mention keyword.
    #[error("this username is reserved")]
    Reserved,
    /// A blank filler or a variation selector.
    #[error("a username cannot hold invisible characters")]
    Invisible,
    /// Starts with something other than a letter or digit.
    #[error("a username starts with a letter or digit")]
    Start,
    /// A character other than a letter, a digit, `_`, `.` or `-`.
    #[error("a username holds only letters, digits, '_', '.' and '-'")]
    Char,
    /// A combining mark that does not follow a letter.
    #[error("a combining mark must follow a letter")]
    MarkPlacement,
    /// More than [`MAX_USERNAME_MARKS`] combining marks in a row.
    #[error("a username cannot stack more than {MAX_USERNAME_MARKS} combining marks")]
    MarkStack,
}

/// What a character is to the rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Letter,
    Digit,
    Separator,
    Mark,
    Filler,
    Other,
}

/// One group per class; the server uses the same Unicode categories.
#[allow(
    clippy::expect_used,
    reason = "a constant pattern, covered by the tests"
)]
static CLASSES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(\p{L})|(\p{Nd})|([\p{Mn}\p{Mc}]))$").expect("a valid pattern")
});

fn class(c: char) -> Class {
    match c {
        '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' => return Class::Filler,
        '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}' => {
            return Class::Filler;
        }
        '_' | '.' | '-' => return Class::Separator,
        'a'..='z' | 'A'..='Z' => return Class::Letter,
        '0'..='9' => return Class::Digit,
        _ => {}
    }
    let mut buf = [0u8; 4];
    let Some(found) = CLASSES.captures(c.encode_utf8(&mut buf)) else {
        return Class::Other;
    };
    if found.get(1).is_some() {
        Class::Letter
    } else if found.get(2).is_some() {
        Class::Digit
    } else {
        Class::Mark
    }
}

/// A new username as sent: trimmed.
///
/// # Errors
///
/// [`UsernameError`] for the first rule broken.
pub fn check_new_username(input: &str) -> Result<String, UsernameError> {
    let name = input.trim();
    let chars = name.chars().count();
    if chars < MIN_USERNAME_CHARS {
        return Err(UsernameError::TooShort);
    }
    if chars > MAX_USERNAME_CHARS {
        return Err(UsernameError::TooLong);
    }
    if RESERVED.iter().any(|r| name.eq_ignore_ascii_case(r)) {
        return Err(UsernameError::Reserved);
    }
    let mut before = None;
    let mut marks = 0usize;
    for c in name.chars() {
        let class = class(c);
        match class {
            Class::Letter | Class::Digit => marks = 0,
            Class::Filler => return Err(UsernameError::Invisible),
            Class::Separator if before.is_none() => return Err(UsernameError::Start),
            Class::Separator => marks = 0,
            Class::Mark => {
                if !matches!(before, Some(Class::Letter | Class::Mark)) {
                    return Err(UsernameError::MarkPlacement);
                }
                marks = marks.saturating_add(1);
                if marks > MAX_USERNAME_MARKS {
                    return Err(UsernameError::MarkStack);
                }
            }
            Class::Other => return Err(UsernameError::Char),
        }
        before = Some(class);
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_server_takes_pass_trimmed() {
        for (typed, sent) in [
            ("  nora ", "nora"),
            ("a1", "a1"),
            ("jan.de-wit_2", "jan.de-wit_2"),
            ("Zoë", "Zoë"),
            ("e\u{0301}ve", "e\u{0301}ve"),
            ("小林", "小林"),
            ("٣ab", "٣ab"),
        ] {
            assert_eq!(check_new_username(typed).as_deref(), Ok(sent));
        }
        assert!(check_new_username(&"字".repeat(MAX_USERNAME_CHARS)).is_ok());
    }

    #[test]
    fn each_broken_rule_is_named() {
        use UsernameError as E;
        for (typed, why) in [
            (" a ", E::TooShort),
            ("", E::TooShort),
            ("Everyone", E::Reserved),
            ("HERE", E::Reserved),
            ("_ab", E::Start),
            (".ab", E::Start),
            ("a b", E::Char),
            ("a\u{200B}b", E::Char),
            ("a\u{1F600}", E::Char),
            ("a\u{3164}b", E::Invisible),
            ("a\u{FE0F}b", E::Invisible),
            ("\u{0301}ab", E::MarkPlacement),
            ("a1\u{0301}", E::MarkPlacement),
            ("a\u{0301}\u{0301}\u{0301}", E::MarkStack),
        ] {
            assert_eq!(check_new_username(typed), Err(why), "{typed:?}");
        }
        assert_eq!(
            check_new_username(&"a".repeat(MAX_USERNAME_CHARS + 1)),
            Err(E::TooLong)
        );
    }
}
