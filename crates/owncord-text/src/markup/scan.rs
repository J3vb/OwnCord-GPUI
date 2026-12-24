//! Port of `Client/src/lib/text/markdownScan.ts` (J3vb/OwnCord, AGPL-3.0):
//! delimiter matching, closer search, code-span and bare-URL extents, and
//! bracket matching. Positions are byte offsets; every decision is on ASCII
//! bytes, so they fall on char boundaries where the client's UTF-16 indexes
//! do.

use super::js;
use std::collections::HashMap;

/// An inline style a delimiter opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineStyle {
    Strong,
    Em,
    Underline,
    Strike,
    Spoiler,
}

/// One delimiter and the styles it opens, outermost first.
#[derive(Debug)]
pub(crate) struct Delim {
    pub(crate) marker: &'static str,
    pub(crate) styles: &'static [InlineStyle],
    /// Index into a [`CloseMemo`].
    slot: usize,
}

use InlineStyle::{Em, Spoiler, Strike, Strong, Underline};

/// Longest markers first: `***` wins over `**`, and `**` over `*`.
const DELIMS: [Delim; 8] = [
    Delim {
        marker: "***",
        styles: &[Strong, Em],
        slot: 0,
    },
    Delim {
        marker: "___",
        styles: &[Underline, Em],
        slot: 1,
    },
    Delim {
        marker: "**",
        styles: &[Strong],
        slot: 2,
    },
    Delim {
        marker: "__",
        styles: &[Underline],
        slot: 3,
    },
    Delim {
        marker: "~~",
        styles: &[Strike],
        slot: 4,
    },
    Delim {
        marker: "||",
        styles: &[Spoiler],
        slot: 5,
    },
    Delim {
        marker: "*",
        styles: &[Em],
        slot: 6,
    },
    Delim {
        marker: "_",
        styles: &[Em],
        slot: 7,
    },
];

fn byte(src: &str, i: usize) -> Option<u8> {
    src.as_bytes().get(i).copied()
}

fn is_word_byte(b: Option<u8>) -> bool {
    b.is_some_and(|b| b.is_ascii_alphanumeric())
}

/// Byte length of the char at `i` (1 past the end or inside a char).
pub(crate) fn char_len_at(src: &str, i: usize) -> usize {
    src.get(i..)
        .and_then(|s| s.chars().next())
        .map_or(1, char::len_utf8)
}

/// Length of the run of `ch` at `i`, counted up to `cap`.
pub(crate) fn run_length(src: &str, i: usize, ch: u8, cap: usize) -> usize {
    src.as_bytes()
        .get(i..)
        .map_or(0, |b| b.iter().take(cap).take_while(|&&c| c == ch).count())
}

/// End (exclusive) of the code span opening at `i`, or `None` when it never
/// closes. Single and double backtick fences.
pub(crate) fn code_span_end(src: &str, i: usize) -> Option<usize> {
    let run = run_length(src, i, b'`', 2);
    let fence = if run == 2 { "``" } else { "`" };
    let from = i.saturating_add(run);
    let close = src.get(from..)?.find(fence)?;
    Some(from.saturating_add(close).saturating_add(run))
}

/// Whether `https?://` (ASCII letters in any case) starts at `i`.
pub(crate) fn url_start_len(src: &str, i: usize) -> Option<usize> {
    let rest = src.as_bytes().get(i..)?;
    let http = rest.get(..4)?;
    if !http.eq_ignore_ascii_case(b"http") {
        return None;
    }
    let s = usize::from(rest.get(4).is_some_and(|b| b.eq_ignore_ascii_case(&b's')));
    let sep = rest.get(4_usize.saturating_add(s)..7_usize.saturating_add(s))?;
    (sep == b"://").then_some(7_usize.saturating_add(s))
}

/// End (exclusive) of a bare URL starting at `i`, or `i` when there is none.
/// Trailing delimiter runs are given back so `**https://a/b**` still closes.
pub(crate) fn url_end(src: &str, i: usize) -> usize {
    if url_start_len(src, i).is_none() {
        return i;
    }
    let tail = src.get(i..).unwrap_or_default();
    let len = tail
        .char_indices()
        .find(|&(_, c)| js::is_space(c) || matches!(c, '<' | '>' | '"' | '\'' | '`'))
        .map_or(tail.len(), |(k, _)| k);
    strip_trailing_delims(src, i.saturating_add(8), i.saturating_add(len))
}

fn strip_trailing_delims(src: &str, min: usize, end: usize) -> usize {
    let mut e = end;
    while e > min {
        let Some(last) = byte(src, e.saturating_sub(1)) else {
            break;
        };
        if !matches!(last, b'*' | b'_' | b'~' | b'|') {
            break;
        }
        let mut k = e.saturating_sub(1);
        while k > min && byte(src, k.saturating_sub(1)) == Some(last) {
            k = k.saturating_sub(1);
        }
        if e.saturating_sub(k) >= 2 {
            e = k;
        } else if last == b'*' || last == b'_' {
            e = e.saturating_sub(1);
        } else {
            break;
        }
    }
    e
}

/// The delimiter opening at `i`, if any. An underscore opens only on a word
/// boundary, so `snake_case_names` stay literal.
pub(crate) fn match_delim(src: &str, i: usize) -> Option<&'static Delim> {
    let rest = src.get(i..)?;
    DELIMS.iter().find(|d| {
        rest.starts_with(d.marker)
            && !(d.marker.starts_with('_')
                && is_word_byte(i.checked_sub(1).and_then(|p| byte(src, p))))
    })
}

/// Closer results already found in one source string, per delimiter: a
/// position the scan reached and the closer it ends at, plus where each run
/// of one delimiter character ends. Keeps closer searches linear, also from
/// inside a long run.
#[derive(Default)]
pub(crate) struct CloseMemo {
    closers: [HashMap<usize, Option<usize>>; 8],
    run_ends: Vec<u32>,
}

impl CloseMemo {
    /// End of the run of equal bytes at `j` (computed once per source).
    fn run_end(&mut self, src: &str, j: usize) -> usize {
        if self.run_ends.is_empty() && !src.is_empty() {
            let bytes = src.as_bytes();
            let mut ends = vec![0_u32; bytes.len()];
            let mut end = bytes.len();
            for k in (0..bytes.len()).rev() {
                if bytes.get(k.saturating_add(1)) != bytes.get(k) {
                    end = k.saturating_add(1);
                }
                if let Some(e) = ends.get_mut(k) {
                    *e = u32::try_from(end).unwrap_or(u32::MAX);
                }
            }
            self.run_ends = ends;
        }
        self.run_ends.get(j).map_or(j, |&e| e as usize)
    }
}

/// `<https://...>` at `i`: its length and the URL inside, if one is there.
pub(crate) fn angle_url(src: &str, i: usize) -> Option<(usize, &str)> {
    if byte(src, i) != Some(b'<') {
        return None;
    }
    let start = i.saturating_add(1);
    let scheme = url_start_len(src, start)?;
    let body = src.get(start.saturating_add(scheme)..)?;
    let len = body
        .char_indices()
        .find(|&(_, c)| js::is_space(c) || c == '<' || c == '>')
        .map_or(body.len(), |(k, _)| k);
    if len == 0 || !body.get(len..)?.starts_with('>') {
        return None;
    }
    let url_end = start.saturating_add(scheme).saturating_add(len);
    let url = src.get(start..url_end)?;
    Some((url_end.saturating_add(1).saturating_sub(i), url))
}

/// Whether `src` ends inside what can be an [`angle_url`].
pub(crate) fn angle_url_open(src: &str) -> bool {
    src.rsplit_once('<').is_some_and(|(_, url)| {
        url_start_len(url, 0).is_some() && !url.contains(|c| js::is_space(c) || c == '>')
    })
}

/// Position of the delimiter run that closes `d`, searching from `from`.
/// Escapes, code spans, angle URLs and bare URLs are skipped.
pub(crate) fn scan_close(src: &str, from: usize, d: &Delim, memo: &mut CloseMemo) -> Option<usize> {
    let mut visited = Vec::new();
    let mut j = from;
    let mut result = None;
    while j < src.len() {
        if let Some(&hit) = memo.closers.get(d.slot).and_then(|k| k.get(&j)) {
            result = hit;
            break;
        }
        visited.push(j);
        match scan_step(src, j, d.marker, memo) {
            None => {
                result = Some(j);
                break;
            }
            Some(next) => j = next,
        }
    }
    if let Some(known) = memo.closers.get_mut(d.slot) {
        for v in visited {
            known.insert(v, result);
        }
    }
    result
}

/// Where the closer scan goes after `j`, or `None` when a closer sits at `j`.
fn scan_step(src: &str, j: usize, marker: &str, memo: &mut CloseMemo) -> Option<usize> {
    let c = byte(src, j).unwrap_or(0);
    if c == b'\\' {
        let next = j.saturating_add(1);
        return Some(next.saturating_add(if next < src.len() {
            char_len_at(src, next)
        } else {
            1
        }));
    }
    if c == b'`'
        && let Some(end) = code_span_end(src, j)
    {
        return Some(end);
    }
    if let Some((len, _)) = angle_url(src, j) {
        return Some(j.saturating_add(len));
    }
    let u = url_end(src, j);
    if u > j {
        return Some(u);
    }
    let ch = marker.as_bytes().first().copied().unwrap_or(0);
    if c != ch {
        return Some(j.saturating_add(char_len_at(src, j)));
    }
    let len = marker.len();
    let run = memo.run_end(src, j).saturating_sub(j);
    let usable = if len > 1 { run >= len } else { run == 1 };
    if usable && (ch != b'_' || !is_word_byte(byte(src, j.saturating_add(len)))) {
        return None;
    }
    Some(j.saturating_add(run))
}

/// For every `open` in `src`, its balanced `close`, in one pass. Escapes
/// swallow the next character; a newline strands whatever is still open.
pub(crate) fn build_matches(src: &str, open: u8, close: u8) -> HashMap<usize, usize> {
    let mut matches = HashMap::new();
    let mut stack = Vec::new();
    let bytes = src.as_bytes();
    let mut j = 0;
    while let Some(&c) = bytes.get(j) {
        if c == b'\\' {
            let next = j.saturating_add(1);
            j = next.saturating_add(if next < bytes.len() {
                char_len_at(src, next)
            } else {
                1
            });
            continue;
        }
        if c == b'\n' {
            stack.clear();
        } else if c == open {
            stack.push(j);
        } else if c == close
            && let Some(o) = stack.pop()
        {
            matches.insert(o, j);
        }
        j = j.saturating_add(1);
    }
    matches
}
