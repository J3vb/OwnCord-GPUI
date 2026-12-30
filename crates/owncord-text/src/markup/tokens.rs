//! The text-run stage of the current client's renderer: bare URLs
//! (`renderMentions` in `contentInline.ts`, `URL_REGEX` and
//! `stripUrlTrailingPunctuation` in `contentRegex.ts`) and the reference
//! tokens of `renderMentionSegment` in `contentMentions.ts` (J3vb/OwnCord,
//! AGPL-3.0). The patterns are the client's, on `regex` (finite automata, no
//! backtracking), with JavaScript's ASCII `\d` and `\w` and its `\s` spelled
//! out.

use super::js::{self, SPACE_CLASS};
use owncord_proto::{ChannelId, MessageId};
use regex::{NoExpand, Regex};
use std::borrow::Cow;
use std::sync::LazyLock;

fn compile(pattern: &str) -> Regex {
    // The patterns are constants covered by tests.
    #[allow(clippy::expect_used)]
    Regex::new(pattern).expect("valid pattern")
}

static URL: LazyLock<Regex> =
    LazyLock::new(|| compile(&format!(r#"https?://[^{SPACE_CLASS}<>"']+"#)));
static MESSAGE_LINK: LazyLock<Regex> =
    LazyLock::new(|| compile(r"owncord://message/[0-9]+/[0-9]+"));
static INVITE_LINK: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"owncord://invite/[A-Za-z0-9_%-]+(?:\?host=[A-Za-z0-9_.:%\[\]-]*[A-Za-z0-9_%\]-](?:&fp=[0-9a-fA-F]{64})?)?",
    )
});
static ID_MENTION: LazyLock<Regex> = LazyLock::new(|| compile(r"<@([0-9]{1,15})>"));
static ROLE_MENTION: LazyLock<Regex> = LazyLock::new(|| compile(r"<@&([0-9]{1,15})>"));
static NAME_MENTION: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(^|[^\p{L}\p{N}_@])@([\p{L}\p{N}_.-]+)(@?)"));
static CHANNEL_NAME: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(^|[^\p{L}\p{N}_#])#([\p{L}\p{N}_-]+)"));
static EMOJI: LazyLock<Regex> = LazyLock::new(|| compile(r":([A-Za-z0-9_]{2,32}):"));

/// The longest name after `@` or `#`, in characters. The patterns take the
/// whole run and [`cut_name`] cuts it: counted in the pattern, the Unicode
/// classes would be compiled once per character, megabytes of them (G-282).
const MAX_NAME: usize = 64;

/// The part of a run of name characters that is the name.
pub(crate) fn cut_name(run: &str) -> &str {
    let end = run.char_indices().nth(MAX_NAME).map(|(at, _)| at);
    end.and_then(|end| run.get(..end)).unwrap_or(run)
}

/// Calls `found(start, end, name, address)` for each match of `pattern`,
/// whose second group is a run of name characters behind its sign. `address`
/// is set when an `@` follows. The search goes on after the cut of a longer
/// run, as it did when the pattern counted.
fn names<'a>(pattern: &Regex, text: &'a str, mut found: impl FnMut(usize, usize, &'a str, bool)) {
    let mut at = 0;
    while let Some(c) = pattern.captures_at(text, at) {
        let (Some(all), Some(run)) = (c.get(0), c.get(2)) else {
            return;
        };
        let name = cut_name(run.as_str());
        let end = run.start().saturating_add(name.len());
        let cut = end < run.end();
        found(
            run.start().saturating_sub(1),
            end,
            name,
            !cut && all.end() > run.end(),
        );
        at = if cut { end } else { all.end() };
    }
}

/// Everything that may name a server in a link that opens an invite, in this
/// client or the other one.
static ANY_INVITE: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?i:owncord(?:-next)?)://invite/[A-Za-z0-9_%-]+(?:\?(?:[A-Za-z0-9_.:%\[\]=&-]*[A-Za-z0-9_%\]=-])?)?",
    )
});

/// `text` as it was written, with `word` for each pasted invite in it: such a
/// link can name its server.
pub fn replace_invites<'a>(text: &'a str, word: &str) -> Cow<'a, str> {
    if !text.contains("://") {
        return Cow::Borrowed(text);
    }
    ANY_INVITE.replace_all(text, NoExpand(word))
}

/// What a piece of a text run is, before ids become typed values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    Text,
    /// A bare URL the link policy allows.
    Url,
    MessageLink(ChannelId, MessageId),
    InviteLink {
        code: String,
        host: Option<String>,
    },
    User(&'a str),
    Role(&'a str),
    Name(&'a str),
    Channel(&'a str),
    Emoji(&'a str),
}

/// `stripUrlTrailingPunctuation`: sentence punctuation after a URL is prose,
/// except one `)` that balances an earlier `(`.
pub(crate) fn strip_url_trailing_punctuation(raw: &str) -> &str {
    let mut stripped = raw.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
    if stripped.len() < raw.len() && raw.as_bytes().get(stripped.len()) == Some(&b')') {
        let opens = stripped.matches('(').count();
        let closes = stripped.matches(')').count();
        if opens > closes {
            stripped = raw
                .get(..stripped.len().saturating_add(1))
                .unwrap_or(stripped);
        }
    }
    if stripped.is_empty() { raw } else { stripped }
}

/// Splits a text run into pieces, calling `emit(start, end, piece)` in order.
/// `is_safe` is the link policy's check for a bare URL.
pub(crate) fn split_text<'a>(
    text: &'a str,
    is_safe: impl Fn(&str) -> bool,
    emit: &mut impl FnMut(usize, usize, Piece<'a>),
) {
    let mut last = 0;
    for m in URL.find_iter(text) {
        if m.start() > last {
            reference_tokens(text, last, m.start(), emit);
        }
        let url = strip_url_trailing_punctuation(m.as_str());
        if is_safe(url) {
            let url_end = m.start().saturating_add(url.len());
            emit(m.start(), url_end, Piece::Url);
            if url_end < m.end() {
                emit(url_end, m.end(), Piece::Text);
            }
        } else {
            emit(m.start(), m.end(), Piece::Text);
        }
        last = m.end();
    }
    if last < text.len() {
        reference_tokens(text, last, text.len(), emit);
    }
}

/// `renderMentionSegment` over `text[from..to]`, every reference resolving.
fn reference_tokens<'a>(
    full: &'a str,
    from: usize,
    to: usize,
    emit: &mut impl FnMut(usize, usize, Piece<'a>),
) {
    let text = full.get(from..to).unwrap_or_default();
    let mut found: Vec<(usize, usize, Piece<'a>)> = Vec::new();
    let whole = |re: &Regex,
                 make: &dyn Fn(&'a str, &'a str) -> Option<Piece<'a>>,
                 found: &mut Vec<(usize, usize, Piece<'a>)>| {
        for c in re.captures_iter(text) {
            if let Some(m) = c.get(0) {
                let group = c.get(1).map_or("", |g| g.as_str());
                if let Some(piece) = make(m.as_str(), group) {
                    found.push((m.start(), m.end(), piece));
                }
            }
        }
    };
    if text.contains("owncord://") {
        whole(&MESSAGE_LINK, &message_link, &mut found);
        whole(&INVITE_LINK, &invite_link, &mut found);
    }
    if text.contains("<@") {
        whole(&ID_MENTION, &|_, g| Some(Piece::User(g)), &mut found);
        whole(&ROLE_MENTION, &|_, g| Some(Piece::Role(g)), &mut found);
    }
    if text.contains('@') {
        names(&NAME_MENTION, text, |start, end, name, address| {
            // Address-shaped, e.g. "@bob@example.com", is no mention.
            if !address {
                found.push((start, end, Piece::Name(name)));
            }
        });
    }
    if text.contains('#') {
        names(&CHANNEL_NAME, text, |start, end, name, _| {
            found.push((start, end, Piece::Channel(name)));
        });
    }
    if text.contains(':') {
        whole(&EMOJI, &|_, g| Some(Piece::Emoji(g)), &mut found);
    }
    // An emoji token running into a pasted link (`see:owncord://...`) gives
    // way: the client shows the link unless the server has an emoji by that
    // shortcode, which the parser cannot know.
    let links: Vec<(usize, usize)> = found
        .iter()
        .filter(|(_, _, p)| matches!(p, Piece::MessageLink(..) | Piece::InviteLink { .. }))
        .map(|&(s, e, _)| (s, e))
        .collect();
    found.retain(|(s, e, p)| {
        !matches!(p, Piece::Emoji(_)) || !links.iter().any(|&(ls, le)| *s < le && ls < *e)
    });
    found.sort_by_key(|&(start, _, _)| start);
    let mut last = 0;
    for (start, end, piece) in found {
        if start < last {
            continue; // overlapping token, keep the first
        }
        if start > last {
            emit(
                from.saturating_add(last),
                from.saturating_add(start),
                Piece::Text,
            );
        }
        emit(from.saturating_add(start), from.saturating_add(end), piece);
        last = end;
    }
    if last < text.len() {
        emit(from.saturating_add(last), to, Piece::Text);
    }
}

/// Largest integer a JavaScript number holds exactly.
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

fn safe_id(raw: &str) -> Option<i64> {
    raw.parse::<i64>()
        .ok()
        .filter(|&n| n > 0 && n <= MAX_SAFE_INTEGER)
}

/// `parseMessageLink` (`lib/nav/deepLink.ts`) on a `MESSAGE_LINK` match.
fn message_link<'a>(m: &'a str, _: &'a str) -> Option<Piece<'a>> {
    let rest = m.strip_prefix("owncord://message/")?;
    let (channel, message) = rest.split_once('/')?;
    Some(Piece::MessageLink(
        ChannelId::new(safe_id(channel)?)?,
        MessageId::new(safe_id(message)?)?,
    ))
}

/// `parseInviteLink` (`lib/nav/deepLink.ts`) on an `INVITE_LINK` match.
fn invite_link<'a>(m: &'a str, _: &'a str) -> Option<Piece<'a>> {
    let rest = m.strip_prefix("owncord://invite/")?;
    let (segment, query) = rest.split_once('?').unwrap_or((rest, ""));
    // decodeURIComponent; a malformed escape keeps the raw segment.
    let code = percent_decode(segment.as_bytes(), false)
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| segment.to_owned());
    let code = js::trim(&code);
    if code.is_empty() {
        return None;
    }
    Some(Piece::InviteLink {
        code: code.to_owned(),
        host: search_param(query, "host"),
    })
}

/// `new URLSearchParams(query).get(name)?.trim()`, empty as `None`.
fn search_param(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = String::from_utf8_lossy(&percent_decode(key.as_bytes(), true)?).into_owned();
            if key != name {
                return None;
            }
            let value =
                String::from_utf8_lossy(&percent_decode(value.as_bytes(), true)?).into_owned();
            Some(js::trim(&value).to_owned())
        })
        .filter(|v| !v.is_empty())
}

/// Percent-decodes `raw`. In form mode (`URLSearchParams`) `+` is a space and
/// a bad escape is kept as written; otherwise a bad escape is `None`.
fn percent_decode(raw: &[u8], form: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        let hex = raw
            .get(i.saturating_add(1)..i.saturating_add(3))
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i = i.saturating_add(3);
                continue;
            }
            (b'%', None) if !form => return None,
            (b'+', _) if form => out.push(b' '),
            _ => out.push(b),
        }
        i = i.saturating_add(1);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::RegexBuilder;

    /// The names in `text` as (start, end), read by the current client's
    /// pattern, which counts to 64 itself.
    fn counted(pattern: &Regex, text: &str) -> Vec<(usize, usize)> {
        let all = pattern.captures_iter(text);
        all.filter(|c| c.get(3).is_none_or(|g| g.is_empty()))
            .map(|c| (c.get(1).unwrap().end(), c.get(2).unwrap().end()))
            .collect()
    }

    fn found(pattern: &Regex, text: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        names(pattern, text, |start, end, _, address| {
            if !address {
                out.push((start, end));
            }
        });
        out
    }

    /// Edge case: a name longer than 64 characters, and what stands behind
    /// the cut.
    #[test]
    fn a_long_name_is_cut_where_the_clients_pattern_stops() {
        let at = compile(r"(^|[^\p{L}\p{N}_@])@([\p{L}\p{N}_.-]{1,64})(@?)");
        let hash = compile(r"(^|[^\p{L}\p{N}_#])#([\p{L}\p{N}_-]{1,64})");
        let runs = [63, 64, 65, 70, 129].map(|n| "ä".repeat(n));
        let mut parts = vec!["@", "#", "-", ".", " ", "x", "@b", "-@b", "-#b", "\u{301}"];
        parts.extend(runs.iter().map(String::as_str));
        for a in ["@", "#", " @", "x@", "-#", "@@", "##"] {
            for b in &parts {
                for c in &parts {
                    for d in ["", "@", "-@b", ".#b", " @b #c"] {
                        let text = format!("{a}{b}{c}{d}");
                        assert_eq!(found(&NAME_MENTION, &text), counted(&at, &text), "{text}");
                        assert_eq!(found(&CHANNEL_NAME, &text), counted(&hash, &text), "{text}");
                    }
                }
            }
        }
    }

    /// Edge case: a class behind a count compiles once per repetition; the
    /// mention patterns took megabytes that way.
    #[test]
    fn the_patterns_stay_small() {
        for pattern in [
            &URL,
            &MESSAGE_LINK,
            &INVITE_LINK,
            &ID_MENTION,
            &ROLE_MENTION,
            &NAME_MENTION,
            &CHANNEL_NAME,
            &EMOJI,
        ] {
            let small = RegexBuilder::new(pattern.as_str())
                .size_limit(128 * 1024)
                .build();
            assert!(small.is_ok(), "{}", pattern.as_str());
        }
    }
}
