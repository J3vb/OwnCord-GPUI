//! Message search text: the filter tokens a query holds, the words to
//! highlight in a hit, where they match, and the short preview a result row
//! shows (OwnCord `docs/api.md` "GET /api/v1/search", "Filters").

use std::ops::Range;

use unicode_normalization::char::is_combining_mark;

/// The filter keys the server reads out of a query (`key:value`).
pub const FILTER_KEYS: [&str; 8] = [
    "from", "in", "before", "after", "during", "has", "mentions", "pinned",
];

/// Words shorter than this (in characters) are not highlighted.
const MIN_TERM_CHARS: usize = 2;

/// A preview whose first hit lies further in than this many characters
/// starts this many characters before it.
const PREVIEW_LEAD: usize = 60;

/// Most characters a preview shows (ellipses not counted).
pub const PREVIEW_CHARS: usize = 200;

/// Whether `key` (any case) is a filter key.
pub fn is_filter_key(key: &str) -> bool {
    FILTER_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key))
}

/// A `key:value` filter token for a query. The value is quoted when it holds
/// white space; quote marks in it are dropped, since the server's grammar
/// cannot carry them.
pub fn filter_token(key: &str, value: &str) -> String {
    let value: String = value.chars().filter(|c| *c != '"').collect();
    if value.chars().any(char::is_whitespace) {
        format!("{key}:\"{value}\"")
    } else {
        format!("{key}:{value}")
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

/// The words of `query` to highlight in a hit: white-space separated tokens,
/// filter tokens dropped (a quoted value runs to its closing quote, spaces
/// included, or to the end), quote marks removed, each token split where the
/// server splits words (anything but letters, digits and marks), and words
/// under two characters left out. Mirrors the server's query lexer.
pub fn highlight_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut rest = query;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = rest.get(..end).unwrap_or(rest);
        let filter = token
            .split_once(':')
            .filter(|(key, _)| !key.is_empty() && is_filter_key(key));
        let mut next = end;
        match filter {
            Some((key, value)) if value.starts_with('"') => {
                // `key:"` then the value up to the closing quote.
                let open = key.len().saturating_add(2);
                next = rest
                    .get(open..)
                    .and_then(|after| after.find('"'))
                    .map_or(rest.len(), |close| {
                        open.saturating_add(close).saturating_add(1)
                    });
            }
            Some(_) => {}
            None => {
                for part in token.split(|c: char| !is_word_char(c)) {
                    if part.chars().count() >= MIN_TERM_CHARS {
                        terms.push(part.to_owned());
                    }
                }
            }
        }
        rest = rest.get(next..).unwrap_or("");
    }
    terms
}

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// The byte length of `term` matched case-insensitively at the start of
/// `text`, compared letter by letter so offsets stay on the original text.
fn match_len(text: &str, term: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    let mut len = 0;
    for want in term.chars() {
        let (at, got) = chars.next()?;
        if !same_letter(got, want) {
            return None;
        }
        len = at.saturating_add(got.len_utf8());
    }
    (len > 0).then_some(len)
}

/// Where `terms` occur in `text`: byte ranges in order, never overlapping,
/// compared case-insensitively letter by letter. At each place the longest
/// matching term wins.
pub fn hit_ranges(text: &str, terms: &[String]) -> Vec<Range<usize>> {
    let mut sorted: Vec<&str> = terms
        .iter()
        .map(String::as_str)
        .filter(|t| !t.is_empty())
        .collect();
    sorted.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
    let mut hits = Vec::new();
    if sorted.is_empty() {
        return hits;
    }
    let mut skip_to = 0;
    for (at, _) in text.char_indices() {
        if at < skip_to {
            continue;
        }
        let tail = text.get(at..).unwrap_or("");
        if let Some(len) = sorted.iter().find_map(|t| match_len(tail, t)) {
            let end = at.saturating_add(len);
            hits.push(at..end);
            skip_to = end;
        }
    }
    hits
}

/// A result row's text: a window of the hit's plain text with the matched
/// words marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// The text shown, with a leading and trailing ellipsis where it was cut.
    pub text: String,
    /// Byte ranges of `text` to highlight.
    pub hits: Vec<Range<usize>>,
}

/// The preview of `plain` for `terms`: at most [`PREVIEW_CHARS`] characters,
/// starting [`PREVIEW_LEAD`] characters before the first hit when that lies
/// further in, with ellipses where text was cut.
pub fn preview(plain: &str, terms: &[String]) -> Preview {
    let first = hit_ranges(plain, terms).first().map(|r| r.start);
    let start_char = first
        .map(|byte| plain.get(..byte).unwrap_or("").chars().count())
        .filter(|chars| *chars > PREVIEW_LEAD)
        .map_or(0, |chars| chars.saturating_sub(PREVIEW_LEAD));
    let start = plain
        .char_indices()
        .nth(start_char)
        .map_or(plain.len(), |(i, _)| i);
    let tail = plain.get(start..).unwrap_or("");
    let end = tail
        .char_indices()
        .nth(PREVIEW_CHARS)
        .map_or(plain.len(), |(i, _)| start.saturating_add(i));
    let mut text = String::new();
    if start > 0 {
        text.push(crate::ELLIPSIS);
    }
    text.push_str(plain.get(start..end).unwrap_or(""));
    if end < plain.len() {
        text.push(crate::ELLIPSIS);
    }
    let hits = hit_ranges(&text, terms);
    Preview { text, hits }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn terms(q: &str) -> Vec<String> {
        highlight_terms(q)
    }

    #[test]
    fn filters_are_not_highlighted() {
        assert_eq!(terms("deploy from:alex in:#ops"), ["deploy"]);
        assert_eq!(terms("From:alex HAS:file"), Vec::<String>::new());
        assert_eq!(
            terms(r#"from:"ann lee" release notes"#),
            ["release", "notes"]
        );
        assert_eq!(terms(r#"from:"ann lee release"#), Vec::<String>::new());
    }

    #[test]
    fn only_filter_keys_count_as_filters() {
        assert_eq!(terms("note:x 12:30"), ["note", "12", "30"]);
        assert_eq!(terms("http://example.org"), ["http", "example", "org"]);
        assert_eq!(terms(":x"), Vec::<String>::new());
    }

    #[test]
    fn words_split_like_the_server_and_short_ones_drop() {
        assert_eq!(terms(r#""hello" a b c-d e.f.gh"#), ["hello", "gh"]);
        assert_eq!(terms("café naïve 日本"), ["café", "naïve", "日本"]);
    }

    #[test]
    fn hits_ignore_case_and_prefer_the_longest_term() {
        let t = vec!["dep".to_owned(), "deploy".to_owned()];
        let text = "We DEPLOY, then deploy again; dep.";
        let got: Vec<&str> = hit_ranges(text, &t).into_iter().map(|r| &text[r]).collect();
        assert_eq!(got, ["DEPLOY", "deploy", "dep"]);
    }

    #[test]
    fn hits_keep_offsets_on_text_whose_lowercase_is_longer() {
        let t = vec!["istanbul".to_owned()];
        let text = "İstanbul and istanbul";
        let got: Vec<&str> = hit_ranges(text, &t).into_iter().map(|r| &text[r]).collect();
        assert_eq!(got, ["istanbul"]);
        let t = vec!["straße".to_owned()];
        assert_eq!(hit_ranges("STRASSE Straße", &t), vec![(8..15)]);
    }

    #[test]
    fn a_short_text_is_shown_whole() {
        let p = preview("ship the deploy today", &terms("deploy"));
        assert_eq!(p.text, "ship the deploy today");
        assert_eq!(&p.text[p.hits[0].clone()], "deploy");
    }

    #[test]
    fn a_late_hit_is_windowed() {
        let plain = format!("{}needle{}", "a ".repeat(100), "b ".repeat(200));
        let p = preview(&plain, &terms("needle"));
        assert!(p.text.starts_with(crate::ELLIPSIS));
        assert!(p.text.ends_with(crate::ELLIPSIS));
        assert_eq!(p.text.chars().count(), PREVIEW_CHARS + 2);
        assert_eq!(&p.text[p.hits[0].clone()], "needle");
        let before: usize = p.text[..p.hits[0].start].chars().count();
        assert_eq!(before, PREVIEW_LEAD + 1);
    }

    #[test]
    fn an_early_hit_keeps_the_start() {
        let plain = format!("needle {}", "x".repeat(300));
        let p = preview(&plain, &terms("needle"));
        assert!(p.text.starts_with("needle"));
        assert!(p.text.ends_with(crate::ELLIPSIS));
    }

    #[test]
    fn filter_tokens_quote_spaces_and_drop_quotes() {
        assert_eq!(filter_token("from", "alex"), "from:alex");
        assert_eq!(filter_token("from", "ann lee"), r#"from:"ann lee""#);
        assert_eq!(filter_token("in", r#"we"ird"#), "in:weird");
        assert_eq!(
            terms(&filter_token("from", "ann \"lee\" x")),
            Vec::<String>::new()
        );
    }

    proptest! {
        #[test]
        fn hits_are_ordered_disjoint_and_on_char_boundaries(
            text in "\\PC{0,80}",
            q in "\\PC{0,30}",
        ) {
            let t = highlight_terms(&q);
            let hits = hit_ranges(&text, &t);
            let mut end = 0;
            for r in &hits {
                prop_assert!(r.start >= end && r.start < r.end);
                prop_assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
                end = r.end;
            }
            let p = preview(&text, &t);
            prop_assert!(p.text.chars().count() <= PREVIEW_CHARS + 2);
            for r in &p.hits {
                prop_assert!(p.text.get(r.clone()).is_some());
            }
        }

        #[test]
        fn a_filter_token_never_leaks_into_the_terms(
            key in proptest::sample::select(FILTER_KEYS.to_vec()),
            value in "\\PC{0,20}",
        ) {
            prop_assert!(highlight_terms(&filter_token(key, &value)).is_empty());
        }
    }
}
