//! The built-in commands of the message box: a message that starts with
//! `/shrug`, `/tableflip`, `/unflip`, `/spoiler` or `/me` is rewritten before
//! it is sent, so the server only sees ordinary text. Port of
//! `Client/src/features/messaging/slashCommands.ts` (J3vb/OwnCord, AGPL-3.0).

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::markup::{cut_name, js, scan};

/// A built-in command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashCommand {
    /// Puts a shrug after the text.
    Shrug,
    /// Puts a flipped table after the text.
    Tableflip,
    /// Puts the table back after the text.
    Unflip,
    /// The text as a spoiler.
    Spoiler,
    /// The text in italics.
    Me,
}

/// What a command makes of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slashed {
    /// The text to send.
    Text(String),
    /// The command needs text and has none: nothing to send.
    NeedsText(SlashCommand),
}

/// The backslash and underscores are escaped, so the markup shows them.
const SHRUG: &str = r"¯\\\_(ツ)\_/¯";
const TABLEFLIP: &str = "(╯°□°)╯︵ ┻━┻";
const UNFLIP: &str = r"┬─┬ノ( º \_ ºノ)";

impl SlashCommand {
    /// Every command, in the order of the list.
    pub const ALL: [Self; 5] = [
        Self::Shrug,
        Self::Tableflip,
        Self::Unflip,
        Self::Spoiler,
        Self::Me,
    ];

    /// The name, without the slash.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Shrug => "shrug",
            Self::Tableflip => "tableflip",
            Self::Unflip => "unflip",
            Self::Spoiler => "spoiler",
            Self::Me => "me",
        }
    }

    /// The commands whose name starts with `query`, in any case.
    #[must_use]
    pub fn matching(query: &str) -> Vec<Self> {
        let query = query.to_ascii_lowercase();
        let mut all = Self::ALL.to_vec();
        all.retain(|c| c.name().starts_with(&query));
        all
    }

    fn apply(self, text: &str) -> Slashed {
        let after = |emoticon: &str| match text {
            "" => emoticon.to_owned(),
            _ => format!("{text} {emoticon}"),
        };
        Slashed::Text(match self {
            Self::Shrug => after(SHRUG),
            Self::Tableflip => after(TABLEFLIP),
            Self::Unflip => after(UNFLIP),
            Self::Spoiler | Self::Me if text.is_empty() => return Slashed::NeedsText(self),
            Self::Spoiler => format!("||{}||", in_spoiler(text)),
            Self::Me => format!("_{}_", in_italics(text)),
        })
    }
}

/// `input` rewritten by the command it starts with; `None` when it is an
/// ordinary message, also for a `/word` that is no command.
#[must_use]
pub fn apply(input: &str) -> Option<Slashed> {
    let rest = input.strip_prefix('/')?;
    let end = rest.find(js::is_space).unwrap_or(rest.len());
    let (name, text) = rest.split_at_checked(end)?;
    let command = (SlashCommand::ALL.into_iter()).find(|c| c.name().eq_ignore_ascii_case(name))?;
    Some(command.apply(js::trim(text)))
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric())
}

fn char_before(text: &str, at: usize) -> Option<char> {
    text.get(..at)?.chars().next_back()
}

fn char_from(text: &str, at: usize) -> Option<char> {
    text.get(at..)?.chars().next()
}

fn compile(pattern: &str) -> Regex {
    // The patterns are constants covered by tests.
    #[allow(clippy::expect_used)]
    Regex::new(pattern).expect("valid pattern")
}

static URL: LazyLock<Regex> = LazyLock::new(|| compile(r#"^(?i:https?)://[^\s<>"']+"#));

/// The server's mention rule, but for the length ([`cut_name`]).
static MENTION: LazyLock<Regex> = LazyLock::new(|| compile(r"^@([\p{L}\p{N}_.\-]+)"));

/// What `@` may not stand after to be a mention.
static NO_MENTION_AFTER: LazyLock<Regex> = LazyLock::new(|| compile(r"^[\p{L}\p{N}_@]"));

/// What starts a list, quote or heading at the start of a line.
static LINE_LEAD: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(\n *)(?:([-*+>#])|([0-9]{1,9})([.)]))"));

fn after_word(text: &str, i: usize) -> bool {
    let mut buf = [0; 4];
    char_before(text, i).is_some_and(|c| NO_MENTION_AFTER.is_match(c.encode_utf8(&mut buf)))
}

/// The end of the code span, address or mention that starts at `i`.
fn kept_end(text: &str, i: usize, mentions: bool) -> Option<usize> {
    let tail = text.get(i..)?;
    match tail.chars().next()? {
        '`' => {
            let end = scan::code_span_end(text, i)?;
            (!text.get(i..end)?.contains('\n')).then_some(end)
        }
        'h' | 'H' if !is_word(char_before(text, i)) => {
            Some(i.saturating_add(URL.find(tail)?.end()))
        }
        '@' if mentions && !after_word(text, i) => {
            let name = MENTION.captures(tail)?.get(1)?;
            let end = name.start().saturating_add(cut_name(name.as_str()).len());
            Some(i.saturating_add(end))
        }
        _ => None,
    }
}

/// `text` with `escape` run over each character the markup reads as prose,
/// given with its place. Code spans, addresses and (with `mentions`) mentions
/// go as typed: a backslash in them would show.
fn escape_prose(text: &str, mentions: bool, escape: impl Fn(usize, char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(c) = char_from(text, i) {
        if let Some(end) = kept_end(text, i, mentions) {
            out.push_str(text.get(i..end).unwrap_or_default());
            i = end;
            continue;
        }
        // An unclosed run of backticks is prose, all of it.
        let run = match c {
            '`' => scan::run_length(text, i, b'`', usize::MAX),
            _ => c.len_utf8(),
        };
        if escape(i, c) {
            out.push('\\');
        }
        let end = i.saturating_add(run);
        out.push_str(text.get(i..end).unwrap_or_default());
        i = end;
    }
    out
}

/// Keeps `text` in one paragraph and its last character off what follows it.
fn closed(text: &str) -> String {
    let mut out = (LINE_LEAD.replace_all(text, |m: &Captures<'_>| {
        let part = |n| m.get(n).map_or("", |m| m.as_str());
        format!("{}{}\\{}{}", part(1), part(3), part(2), part(4))
    }))
    .into_owned();
    // An odd run of backslashes would escape the closing marker.
    let run = out.bytes().rev().take_while(|b| *b == b'\\').count();
    if run % 2 == 1 {
        out.push('\\');
    }
    out
}

/// `text` made safe between `||`: no `|` closes it early, and no code block
/// or list takes a part out.
fn in_spoiler(text: &str) -> String {
    // Three backticks or more are no code here, and pair with nothing.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut parts = Vec::new();
    while let Some(at) = rest.find("```") {
        let (before, fence) = rest.split_at_checked(at).unwrap_or((rest, ""));
        let len = scan::run_length(fence, 0, b'`', usize::MAX);
        parts.push((before, len));
        rest = fence.get(len..).unwrap_or_default();
    }
    parts.push((rest, 0));
    for (prose, fence) in parts {
        out.push_str(&escape_prose(prose, false, |_, c| matches!(c, '\\' | '|')));
        out.push_str(&"\\`".repeat(fence));
    }
    closed(&out)
}

/// `text` made safe between `_`: each `_` in the prose is escaped, except
/// within a word (`snake_case`).
fn in_italics(text: &str) -> String {
    closed(&escape_prose(text, true, |i, c| match c {
        '\\' => true,
        '_' => !(is_word(char_before(text, i)) && is_word(char_from(text, i.saturating_add(1)))),
        _ => false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RichText, Run, Style, parse};

    fn text(input: &str) -> String {
        match apply(input) {
            Some(Slashed::Text(text)) => text,
            other => panic!("{input}: {other:?}"),
        }
    }

    #[test]
    fn a_command_rewrites_the_message() {
        for (input, sent) in [
            ("/shrug", SHRUG.to_owned()),
            ("/SHRUG hi", format!("hi {SHRUG}")),
            ("/tableflip", TABLEFLIP.to_owned()),
            ("/TableFlip ugh", format!("ugh {TABLEFLIP}")),
            ("/unflip ok", format!("ok {UNFLIP}")),
            ("/spoiler secret", "||secret||".to_owned()),
            ("/spoiler\nbody", "||body||".to_owned()),
            ("/spoiler one\nline two", "||one\nline two||".to_owned()),
            ("/me  waves  ", "_waves_".to_owned()),
        ] {
            assert_eq!(text(input), sent);
        }
        for input in ["/spoiler", "/spoiler   ", "/me", "/ME"] {
            assert!(
                matches!(apply(input), Some(Slashed::NeedsText(_))),
                "{input}"
            );
        }
    }

    #[test]
    fn other_text_is_an_ordinary_message() {
        for input in [
            "",
            "hello",
            "hi /shrug",
            "\\/shrug",
            " /shrug",
            "\n/spoiler x",
            "/foo bar",
            "/shrugs",
            "/shrug!",
            "/",
            "/ shrug",
            "//shrug",
        ] {
            assert_eq!(apply(input), None, "{input:?}");
        }
    }

    #[test]
    fn code_addresses_and_mentions_go_as_typed() {
        for (input, sent) in [
            (r"/spoiler a|b `c|d\e` f\g", r"||a\|b `c|d\e` f\\g||"),
            ("/spoiler x ``a`|b`` y|z", r"||x ``a`|b`` y\|z||"),
            ("/spoiler a ``b|c", r"||a ``b\|c||"),
            ("/spoiler a `b|\nc` d", "||a `b\\|\nc` d||"),
            (
                r"/spoiler see https://x.test/a|b\c now|",
                r"||see https://x.test/a|b\c now\|||",
            ),
            (
                "/spoiler SEE HTTPS://X.TEST/a|b",
                "||SEE HTTPS://X.TEST/a|b||",
            ),
            ("/spoiler ahttps://x.test|y", r"||ahttps://x.test\|y||"),
            ("/spoiler @a|b", r"||@a\|b||"),
            (
                "/me snake_case and _lead trail_",
                r"_snake_case and \_lead trail\__",
            ),
            ("/me hi @bob_smith ok_", r"_hi @bob_smith ok\__"),
            ("/me a@b_c @@d_e", "_a@b_c @@d_e_"),
            ("/me x@bob_ y", r"_x@bob\_ y_"),
            ("/me pings @_bob here", "_pings @_bob here_"),
            ("/me pings @bob_ here", "_pings @bob_ here_"),
        ] {
            assert_eq!(text(input), sent, "{input}");
        }
    }

    /// The text shown, and whether `on` holds for all of it.
    fn shown(rich: &RichText, on: impl Fn(&Run) -> bool) -> (String, bool) {
        (rich.text().to_owned(), rich.runs().iter().all(on))
    }

    fn hidden(run: &Run) -> bool {
        run.spoiler == Some(0)
    }

    fn italic(run: &Run) -> bool {
        run.style.contains(Style::EM)
    }

    #[test]
    fn a_spoiler_hides_all_it_was_given() {
        for body in [
            "a||b",
            "a|b|c",
            r"a\|b",
            r"end\",
            "one\n- two\n> three\n# four\n1. five\n2) six",
        ] {
            let rich = parse(&text(&format!("/spoiler {body}")));
            assert_eq!(shown(&rich, hidden), (body.into(), true), "{body}");
        }
        let fence = parse(&text("/spoiler look\n```\nsecret\n```"));
        assert!(shown(&fence, hidden).1);
    }

    #[test]
    fn me_is_one_run_of_italics() {
        for body in [
            "does _this_",
            "x_",
            "_x",
            "__init__ ran",
            "snake_case here",
            r"a\",
            r"a\_b",
            "a\n- b",
            "a\n1. b",
        ] {
            let rich = parse(&text(&format!("/me {body}")));
            assert_eq!(shown(&rich, italic), (body.into(), true), "{body}");
        }
        let shrug = parse(&text("/shrug _x"));
        assert_eq!(shrug.text(), r"_x ¯\_(ツ)_/¯");
    }

    /// Edge case: a name ends at its 64th character, and the prose after it
    /// is escaped.
    #[test]
    fn a_long_mention_is_kept_as_typed_up_to_its_end() {
        let name = "a".repeat(64);
        assert_eq!(text(&format!("/me @{name}_ x")), format!(r"_@{name}\_ x_"));
        assert_eq!(text("/me @a_b_ x"), "_@a_b_ x_");
    }

    #[test]
    fn the_list_goes_by_the_start_of_the_name() {
        let names = |q: &str| -> Vec<_> {
            (SlashCommand::matching(q).into_iter())
                .map(SlashCommand::name)
                .collect()
        };
        assert_eq!(names(""), ["shrug", "tableflip", "unflip", "spoiler", "me"]);
        assert_eq!(names("S"), ["shrug", "spoiler"]);
        assert!(names("x").is_empty());
    }
}
