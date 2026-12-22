//! Typed `:joy:` becomes its emoji when a message is sent. Port of
//! `Client/src/features/messaging/shortcodes.ts` (J3vb/OwnCord, AGPL-3.0).
//!
//! Only a lowercase shortcode standing on its own is swapped: a colon pair
//! inside a word, a number or an address stays as typed, and so do code,
//! links and a shortcode escaped with a backslash.

use std::collections::HashMap;

use crate::markup::scan;

/// The most bytes between the colons, and the least.
const NAME_LEN: std::ops::RangeInclusive<usize> = 2..=32;

/// `content` with each shortcode `emoji` knows (without colons) replaced.
/// `emoji` answers `None` for the server's own emoji, which are sent as
/// typed.
pub fn replace_shortcodes<'e>(content: &str, emoji: impl Fn(&str) -> Option<&'e str>) -> String {
    if !content.contains(':') {
        return content.to_owned();
    }
    let brackets = pairs(content, b'[', b']');
    let parens = pairs(content, b'(', b')');
    let bytes = content.as_bytes();
    let at = |i: usize| bytes.get(i).copied();
    let mut out = String::with_capacity(content.len());
    let mut prose = 0;
    let mut i = 0;
    while let Some(b) = at(i) {
        // An escaped opener opens nothing; a code fence is found first.
        let next = i.saturating_add(1);
        if b == b'\\'
            && at(next).is_some_and(|n| matches!(n, b'\\' | b'[' | b'`' | b'<'))
            && !rest(content, next).starts_with("```")
        {
            i = i.saturating_add(2);
            continue;
        }
        let Some(end) = protected_end(content, i, &brackets, &parens) else {
            i = next;
            continue;
        };
        swap(content.get(prose..i).unwrap_or_default(), &emoji, &mut out);
        out.push_str(content.get(i..end).unwrap_or_default());
        i = end;
        prose = end;
    }
    swap(rest(content, prose), &emoji, &mut out);
    out
}

fn rest(s: &str, i: usize) -> &str {
    s.get(i..).unwrap_or_default()
}

/// The end of the code, link or address that starts at `i`.
fn protected_end(
    s: &str,
    i: usize,
    brackets: &HashMap<usize, usize>,
    parens: &HashMap<usize, usize>,
) -> Option<usize> {
    let tail = rest(s, i);
    match tail.as_bytes().first()? {
        b'`' => match tail.strip_prefix("```") {
            Some(body) => {
                let close = body.find("```")?;
                Some(i.saturating_add(close).saturating_add(6))
            }
            None => scan::code_span_end(s, i),
        },
        b'[' => {
            let open = brackets.get(&i)?.saturating_add(1);
            let close = *parens.get(&open)?;
            let url = s.get(open.saturating_add(1)..close)?.trim();
            (!url.is_empty() && !url.contains(char::is_whitespace)).then(|| close.saturating_add(1))
        }
        b'<' => {
            let from = i.saturating_add(1);
            let head = scan::url_start_len(s, from)?;
            let body = from.saturating_add(head);
            let len = rest(s, body).find(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))?;
            let close = body.saturating_add(len);
            (len > 0 && s.as_bytes().get(close) == Some(&b'>')).then(|| close.saturating_add(1))
        }
        b'h' | b'H' => {
            let body = i.saturating_add(scan::url_start_len(s, i)?);
            let tail = rest(s, body);
            let len = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(tail.len());
            (len > 0).then(|| body.saturating_add(len))
        }
        _ => None,
    }
}

/// Each `open` byte and the `close` that balances it on the same line;
/// escaped characters count for nothing.
fn pairs(s: &str, open: u8, close: u8) -> HashMap<usize, usize> {
    let mut found = HashMap::new();
    let mut waiting = Vec::new();
    let mut escaped = false;
    for (i, b) in s.bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'\n' {
            waiting.clear();
        } else if b == open {
            waiting.push(i);
        } else if b == close
            && let Some(start) = waiting.pop()
        {
            found.insert(start, i);
        }
    }
    found
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Appends `prose` to `out`, its shortcodes swapped.
fn swap<'e>(prose: &str, emoji: &impl Fn(&str) -> Option<&'e str>, out: &mut String) {
    let mut copied = 0;
    // A colon right before a shortcode counts as a boundary only when it
    // closed the previous one (`:joy::joy:`), never in `fe80::ab:cd`.
    let mut last_end = None;
    let mut from = 0;
    while let Some(found) = rest(prose, from).find(':') {
        let start = from.saturating_add(found);
        from = start.saturating_add(1);
        let name_len = rest(prose, from)
            .bytes()
            .take(NAME_LEN.end().saturating_add(1))
            .take_while(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'+' | b'-')
            })
            .count();
        let close = from.saturating_add(name_len);
        let end = close.saturating_add(1);
        if !NAME_LEN.contains(&name_len) || !rest(prose, close).starts_with(':') {
            continue;
        }
        let before = prose.get(..start).unwrap_or_default();
        let slashes = before.bytes().rev().take_while(|b| *b == b'\\').count();
        let glued = before.ends_with(is_word)
            || slashes % 2 == 1
            || rest(prose, end).starts_with(is_word)
            || (before.ends_with(':') && last_end != Some(start));
        if glued {
            continue;
        }
        last_end = Some(end);
        from = end;
        if let Some(ch) = prose.get(start.saturating_add(1)..close).and_then(emoji) {
            out.push_str(prose.get(copied..start).unwrap_or_default());
            out.push_str(ch);
            copied = end;
        }
    }
    out.push_str(rest(prose, copied));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(text: &str) -> String {
        replace_shortcodes(text, |name| match name {
            "joy" => Some("\u{1F602}"),
            "thumbsup" | "+1" => Some("\u{1F44D}"),
            _ => None,
        })
    }

    #[test]
    fn a_shortcode_on_its_own_becomes_its_emoji() {
        assert_eq!(
            sent("hi :joy: and :thumbsup:"),
            "hi \u{1F602} and \u{1F44D}"
        );
        assert_eq!(sent(":joy::joy:!"), "\u{1F602}\u{1F602}!");
        assert_eq!(sent("(:joy:)"), "(\u{1F602})");
        assert_eq!(sent(":notanemoji::joy:"), ":notanemoji:\u{1F602}");
        assert_eq!(sent("\\\\:joy:"), "\\\\\u{1F602}");
        assert_eq!(sent("\u{1F602} :joy: \u{e9}"), "\u{1F602} \u{1F602} \u{e9}");
    }

    #[test]
    fn code_links_addresses_and_words_stay_as_typed() {
        for text in [
            ":notanemoji:",
            "`:joy:` and\n```\n:joy:\n```",
            "\\:joy:",
            "https://ex.com/a:joy:b",
            "<https://ex.com/w:cool:x>",
            "<HTTPS://ex.com/:joy:>",
            "\\https://ex.com/:joy:",
            "[docs](https://ex.com/a:joy:b)",
            "[docs](https://ex.com/a\\):joy:)",
            "MAC 00:1A:2B:AB:CD:EF",
            "fe80::ab:cd",
            "status:OK:done",
            "ratio 1:100:1",
            "score 3:+1:2",
            "a:joy:b",
            "\u{e9}:joy:",
            "10:30:45",
            ":JOY:",
            "`a\n:joy:`",
            "``a`:joy:``",
            "\\```\na``:joy:\n```",
        ] {
            assert_eq!(sent(text), text);
        }
    }

    #[test]
    fn only_a_whole_link_protects_its_text() {
        assert_eq!(
            sent("[docs](https://ex.com/a_(b):joy:) :joy:"),
            "[docs](https://ex.com/a_(b):joy:) \u{1F602}"
        );
        assert_eq!(
            sent("[a :joy:](https://ex.com/a b)"),
            "[a \u{1F602}](https://ex.com/a b)"
        );
        assert_eq!(
            sent("\\[a :joy:](https://ex.com)"),
            "\\[a \u{1F602}](https://ex.com)"
        );
    }

    #[test]
    fn long_runs_of_openers_and_colons_stay_quick() {
        let start = std::time::Instant::now();
        for unit in ["[", "(", ":", ":a", "<https://", "`[(", "\\"] {
            let text = unit.repeat(20_000);
            assert_eq!(sent(&text), text);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }
}
