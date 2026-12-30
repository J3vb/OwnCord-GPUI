//! The scanner: at each place the language's patterns are tried in order,
//! then a word, which is coloured when it is a keyword. A pattern gets the
//! text before the place, for what it looks back at, and the text from it,
//! and says how many bytes it takes.
//!
//! Ported from J3vb/OwnCord
//! `Client/src/features/messaging/content/syntaxHighlight.ts` (AGPL-3.0).

use super::{Token, TokenStyle};

pub(super) type Matcher = fn(&str, &str) -> Option<usize>;

/// What one language colours.
pub(super) struct Spec {
    pub(super) patterns: &'static [(Matcher, TokenStyle)],
    /// Separated by spaces.
    pub(super) keywords: &'static str,
    /// Keywords are written in lower case and match in any case (SQL).
    pub(super) ignore_case: bool,
}

pub(super) fn tokens(code: &str, spec: &Spec) -> Vec<Token> {
    let mut out = Vec::new();
    let mut at = 0_usize;
    while let Some((before, rest)) = code.split_at_checked(at)
        && let Some((len, style)) = next(before, rest, spec)
    {
        let end = at.saturating_add(len);
        if let Some(style) = style {
            out.push(Token {
                range: at..end,
                style,
            });
        }
        at = end;
    }
    out
}

/// How many bytes what starts `rest` takes, and its colour; `None` at the
/// end.
fn next(before: &str, rest: &str, spec: &Spec) -> Option<(usize, Option<TokenStyle>)> {
    let first = rest.chars().next()?;
    let found = spec.patterns.iter().find_map(|&(pattern, style)| {
        let len = pattern(before, rest).filter(|&len| len > 0)?;
        Some((len, Some(style)))
    });
    Some(found.unwrap_or_else(|| match word(rest) {
        Some(len) => {
            let word = rest.get(..len).unwrap_or_default();
            (len, keyword(word, spec).then_some(TokenStyle::Keyword))
        }
        None => (first.len_utf8(), None),
    }))
}

fn keyword(word: &str, spec: &Spec) -> bool {
    spec.keywords.split(' ').any(|k| {
        if spec.ignore_case {
            k.eq_ignore_ascii_case(word)
        } else {
            k == word
        }
    })
}

/// The bytes of `rest` that `tail`, its end, leaves over.
fn taken(rest: &str, tail: &str) -> Option<usize> {
    Some(rest.len().saturating_sub(tail.len()))
}

/// Where JavaScript's `.` and `$` see the end of a line.
fn line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn line_start(before: &str) -> bool {
    before.chars().next_back().is_none_or(line_end)
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn word(rest: &str) -> Option<usize> {
    rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$'))
        .then(|| rest.trim_start_matches(|c| name_char(c) || c == '$'))
        .and_then(|tail| taken(rest, tail))
}

/// To the end of the line, `\n` only.
fn to_newline(rest: &str) -> usize {
    rest.find('\n').unwrap_or(rest.len())
}

/// Up to and with `close`, looked for after the `open` bytes, or all of it.
fn closed_or_all(rest: &str, open: usize, close: &str) -> usize {
    rest.get(open..)
        .and_then(|body| body.find(close))
        .map_or(rest.len(), |at| {
            open.saturating_add(at).saturating_add(close.len())
        })
}

pub(super) fn slash_comment(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("//").then(|| to_newline(rest))
}

pub(super) fn block_comment(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("/*").then(|| closed_or_all(rest, 2, "*/"))
}

pub(super) fn hash_comment(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with('#').then(|| to_newline(rest))
}

pub(super) fn sql_comment(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("--").then(|| to_newline(rest))
}

/// A string in `quote` with backslash escapes; it may be left open. One that
/// is not `multiline` ends before the line does.
fn escaped(rest: &str, quote: char, multiline: bool) -> Option<usize> {
    let mut tail = rest.strip_prefix(quote)?;
    loop {
        let mut chars = tail.chars();
        match chars.next() {
            Some('\\') if chars.next().is_some_and(|c| !line_end(c)) => {}
            Some('\\') | None => break,
            Some(c) if c == quote || (c == '\n' && !multiline) => break,
            Some(_) => {}
        }
        tail = chars.as_str();
    }
    taken(rest, tail.strip_prefix(quote).unwrap_or(tail))
}

pub(super) fn double_quoted(_: &str, rest: &str) -> Option<usize> {
    escaped(rest, '"', false)
}

pub(super) fn single_quoted(_: &str, rest: &str) -> Option<usize> {
    escaped(rest, '\'', false)
}

pub(super) fn backticked(_: &str, rest: &str) -> Option<usize> {
    escaped(rest, '`', true)
}

pub(super) fn number(_: &str, rest: &str) -> Option<usize> {
    let digit = |c: char| c.is_ascii_digit();
    let digits = |c: char| c.is_ascii_digit() || c == '_';
    let hex = |c: char| c.is_ascii_hexdigit() || c == '_';
    if !rest.starts_with(digit) {
        return None;
    }
    let based = rest
        .strip_prefix('0')
        .and_then(|t| t.strip_prefix(['x', 'X', 'b', 'B', 'o', 'O']))
        .filter(|t| t.starts_with(hex));
    let tail = if let Some(t) = based {
        t.trim_start_matches(hex)
    } else {
        let mut tail = rest.trim_start_matches(digits);
        if let Some(t) = tail.strip_prefix('.').filter(|t| t.starts_with(digit)) {
            tail = t.trim_start_matches(digits);
        }
        if let Some(t) = tail.strip_prefix(['e', 'E']) {
            let t = t.strip_prefix(['+', '-']).unwrap_or(t);
            if t.starts_with(digit) {
                tail = t.trim_start_matches(digit);
            }
        }
        tail
    };
    taken(
        rest,
        tail.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '_'),
    )
}

/// A preprocessor line's word: `#include`, `#define`.
pub(super) fn directive(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('#')?.trim_start_matches([' ', '\t']);
    let lower = |c: char| c.is_ascii_lowercase();
    tail.starts_with(lower)
        .then(|| tail.trim_start_matches(lower))
        .and_then(|t| taken(rest, t))
}

/// The file and hunk lines of a unified diff.
pub(super) fn diff_header(before: &str, rest: &str) -> Option<usize> {
    let named = ["diff --git ", "index ", "@@"]
        .iter()
        .any(|p| rest.starts_with(p));
    let file = rest
        .strip_prefix("+++")
        .or_else(|| rest.strip_prefix("---"))
        .is_some_and(|t| {
            t.chars()
                .next()
                .is_none_or(|c| matches!(c, ' ' | '\t') || line_end(c))
        });
    (line_start(before) && (named || file)).then(|| to_newline(rest))
}

pub(super) fn inserted_line(before: &str, rest: &str) -> Option<usize> {
    (line_start(before) && rest.starts_with('+')).then(|| to_newline(rest))
}

pub(super) fn deleted_line(before: &str, rest: &str) -> Option<usize> {
    (line_start(before) && rest.starts_with('-')).then(|| to_newline(rest))
}

/// Python's `"""` and `'''`, which must be closed.
pub(super) fn triple_quoted(_: &str, rest: &str) -> Option<usize> {
    ["\"\"\"", "'''"].iter().find_map(|q| {
        let body = rest.strip_prefix(q)?;
        Some(body.find(q)?.saturating_add(6))
    })
}

/// A Python string, with up to two of its prefix letters.
pub(super) fn prefixed_string(_: &str, rest: &str) -> Option<usize> {
    let letter = |c: char| matches!(c, 'r' | 'b' | 'f' | 'u');
    let tail = rest.trim_start_matches(letter);
    let prefix = rest.len().saturating_sub(tail.len());
    if prefix > 2 {
        return None;
    }
    let len = double_quoted("", tail).or_else(|| single_quoted("", tail))?;
    Some(prefix.saturating_add(len))
}

/// Rust's `r"…"` and `r#"…"#`.
pub(super) fn raw_string(_: &str, rest: &str) -> Option<usize> {
    let body = rest
        .strip_prefix('r')?
        .trim_start_matches('#')
        .strip_prefix('"')?;
    let close = body.find('"')?;
    let tail = body.get(close..)?.strip_prefix('"')?;
    taken(rest, tail.trim_start_matches('#'))
}

/// Rust's `'a'`: one character or one escape.
pub(super) fn char_literal(_: &str, rest: &str) -> Option<usize> {
    let mut chars = rest.strip_prefix('\'')?.chars();
    // As the current client, which counts in UTF-16.
    match chars.next()? {
        '\\' => chars.next().filter(|&c| !line_end(c))?,
        c if matches!(c, '\'' | '\n') || c.len_utf16() > 1 => return None,
        c => c,
    };
    taken(rest, chars.as_str().strip_prefix('\'')?)
}

/// A shell variable: `$name`, `${…}`, `$1`.
pub(super) fn variable(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('$')?;
    if let Some(body) = tail.strip_prefix('{') {
        let end = body.find(['{', '}', '\n'])?;
        let after = body.get(end..)?.strip_prefix('}')?;
        return taken(rest, after);
    }
    let first = tail.chars().next()?;
    if first.is_ascii_alphabetic() || first == '_' {
        taken(rest, tail.trim_start_matches(name_char))
    } else {
        (first.is_ascii_digit() || matches!(first, '?' | '@' | '#' | '*')).then_some(2)
    }
}

fn css_word(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '-'
}

pub(super) fn at_rule(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('@')?;
    tail.starts_with(css_word)
        .then(|| tail.trim_start_matches(css_word))
        .and_then(|t| taken(rest, t))
}

pub(super) fn important(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("!important").then_some("!important".len())
}

/// A CSS property: a whole run of letters and dashes before a colon.
pub(super) fn property(before: &str, rest: &str) -> Option<usize> {
    if !rest.starts_with(css_word) || before.ends_with(css_word) {
        return None;
    }
    let tail = rest.trim_start_matches(css_word);
    tail.trim_start_matches(' ')
        .starts_with(':')
        .then(|| taken(rest, tail))
        .flatten()
}

pub(super) fn hex_colour(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('#')?;
    let after = tail.trim_start_matches(|c: char| c.is_ascii_hexdigit());
    let digits = tail.len().saturating_sub(after.len());
    ((3..=8).contains(&digits) && !after.starts_with(name_char)).then_some(digits.saturating_add(1))
}

const UNITS: [&str; 17] = [
    "px", "em", "rem", "ex", "ch", "%", "vh", "vw", "vmin", "vmax", "s", "ms", "deg", "turn", "fr",
    "pt", "",
];

pub(super) fn css_number(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('-').unwrap_or(rest);
    if !tail.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let tail = tail.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let tail = UNITS.iter().find_map(|unit| tail.strip_prefix(unit))?;
    taken(rest, tail)
}

pub(super) fn html_comment(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("<!--")
        .then(|| closed_or_all(rest, 4, "-->"))
}

pub(super) fn doctype(_: &str, rest: &str) -> Option<usize> {
    const OPEN: &str = "<!DOCTYPE";
    let head = rest.get(..OPEN.len())?;
    if !head.eq_ignore_ascii_case(OPEN) {
        return None;
    }
    let tail = rest
        .get(OPEN.len()..)?
        .trim_start_matches(|c| !matches!(c, '>' | '\n'));
    taken(rest, tail.strip_prefix('>').unwrap_or(tail))
}

pub(super) fn tag(_: &str, rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('<')?;
    let tail = tail.strip_prefix('/').unwrap_or(tail);
    tail.starts_with(|c: char| c.is_ascii_alphabetic())
        .then(|| tail.trim_start_matches(|c| name_char(c) || matches!(c, ':' | '-')))
        .and_then(|t| taken(rest, t))
}

/// Java's text block, which may be left open.
pub(super) fn text_block(_: &str, rest: &str) -> Option<usize> {
    rest.starts_with("\"\"\"")
        .then(|| closed_or_all(rest, 3, "\"\"\""))
}

/// The end of a string whose quote is written twice to stand for itself.
fn doubled(mut tail: &str, quote: char, multiline: bool) -> &str {
    loop {
        let mut chars = tail.chars();
        match chars.next() {
            Some(c) if c == quote => match chars.as_str().strip_prefix(quote) {
                Some(after) => tail = after,
                None => break,
            },
            Some(c) if multiline || c != '\n' => tail = chars.as_str(),
            _ => break,
        }
    }
    tail.strip_prefix(quote).unwrap_or(tail)
}

/// C#'s `@"…"`.
pub(super) fn verbatim_string(_: &str, rest: &str) -> Option<usize> {
    taken(rest, doubled(rest.strip_prefix("@\"")?, '"', true))
}

/// An SQL string: `''` is two of them, side by side.
pub(super) fn sql_string(_: &str, rest: &str) -> Option<usize> {
    let tail = rest
        .strip_prefix('\'')?
        .trim_start_matches(|c| !matches!(c, '\'' | '\n'));
    taken(rest, tail.strip_prefix('\'').unwrap_or(tail))
}

/// A YAML comment: `#` at the start or after a space.
pub(super) fn yaml_comment(before: &str, rest: &str) -> Option<usize> {
    let spaced = before
        .chars()
        .next_back()
        .is_none_or(|c| (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}');
    (spaced && rest.starts_with('#')).then(|| to_newline(rest))
}

/// A YAML `'…'`, only where a value starts, so "don't" stays plain.
pub(super) fn yaml_quoted(before: &str, rest: &str) -> Option<usize> {
    let body = rest.strip_prefix('\'')?;
    let opens = before
        .trim_end_matches([' ', '\t'])
        .chars()
        .next_back()
        .is_none_or(|c| line_end(c) || matches!(c, ':' | '[' | '{' | ',' | '-'));
    opens
        .then(|| doubled(body, '\'', false))
        .and_then(|t| taken(rest, t))
}

fn key_char(c: char) -> bool {
    name_char(c) || matches!(c, '.' | '/' | '-')
}

/// A YAML key: a whole run before a colon that ends it.
pub(super) fn yaml_key(before: &str, rest: &str) -> Option<usize> {
    if !rest.starts_with(key_char) || before.ends_with(key_char) {
        return None;
    }
    let tail = rest.trim_start_matches(key_char);
    let after = tail.trim_start_matches([' ', '\t']).strip_prefix(':')?;
    after
        .chars()
        .next()
        .is_none_or(|c| matches!(c, ' ' | '\t') || line_end(c))
        .then(|| taken(rest, tail))
        .flatten()
}
