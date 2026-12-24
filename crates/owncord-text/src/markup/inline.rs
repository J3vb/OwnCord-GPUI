//! Port of `parseInline` in `Client/src/lib/text/markdown.ts` (J3vb/OwnCord,
//! AGPL-3.0): one left-to-right scan with recursive descent into matched
//! delimiter pairs, nesting capped at six.

use super::js;
use super::scan::{self, CloseMemo, InlineStyle};
use crate::TimestampStyle;

/// Nesting cap, a guard against pathological input.
const MAX_DEPTH: usize = 6;

/// Characters a backslash can neutralise.
const ESCAPABLE: &[u8] = b"\\`*_~|[]()<>#-+.!";

/// Past what a JavaScript `Date` can hold (8.64e12 s) a timestamp stays text.
const MAX_TIMESTAMP: i64 = 8_640_000_000_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Inline<'a> {
    Text(String),
    Code(&'a str),
    /// `[text](url)`; the URL is not validated here.
    Link {
        url: &'a str,
        raw: &'a str,
        children: Vec<Inline<'a>>,
    },
    /// `<https://...>`.
    Url {
        url: &'a str,
        raw: &'a str,
    },
    Timestamp {
        unix: i64,
        style: TimestampStyle,
        raw: &'a str,
    },
    Styled {
        style: InlineStyle,
        children: Vec<Inline<'a>>,
    },
    /// Of a cut text: a `||` that does not close here, but may in the whole.
    Open,
}

enum Token<'a> {
    Text(&'a str, usize),
    Node(Inline<'a>, usize),
}

struct Ctx<'a> {
    src: &'a str,
    depth: usize,
    /// `src` is, or stands in, a text that was cut and may go on.
    cut: bool,
    brackets: std::collections::HashMap<usize, usize>,
    parens: std::collections::HashMap<usize, usize>,
    memo: CloseMemo,
}

/// Tokenizes one run of inline text (no block constructs).
pub(crate) fn parse_inline(src: &str, cut: bool) -> Vec<Inline<'_>> {
    parse_at(src, 0, cut)
}

fn parse_at(src: &str, depth: usize, cut: bool) -> Vec<Inline<'_>> {
    let mut ctx = Ctx {
        src,
        depth,
        cut,
        brackets: if src.contains('[') {
            scan::build_matches(src, b'[', b']')
        } else {
            Default::default()
        },
        parens: if src.contains('(') {
            scan::build_matches(src, b'(', b')')
        } else {
            Default::default()
        },
        memo: CloseMemo::default(),
    };
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    while i < src.len() {
        let token = escape_token(&ctx, i)
            .or_else(|| code_token(&ctx, i))
            .or_else(|| angle_token(&ctx, i))
            .or_else(|| url_token(&ctx, i))
            .or_else(|| link_token(&ctx, i))
            .or_else(|| styled_token(&mut ctx, i))
            .or_else(|| open_token(&ctx, i));
        match token {
            None => {
                debug_assert!(src.is_char_boundary(i));
                let n = scan::char_len_at(src, i);
                buf.push_str(src.get(i..i.saturating_add(n)).unwrap_or_default());
                i = i.saturating_add(n);
            }
            Some(Token::Text(t, end)) => {
                buf.push_str(t);
                i = end;
            }
            Some(Token::Node(node, end)) => {
                if !buf.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut buf)));
                }
                out.push(node);
                i = end;
            }
        }
    }
    if !buf.is_empty() {
        out.push(Inline::Text(buf));
    }
    out
}

fn byte_at(src: &str, i: usize) -> u8 {
    src.as_bytes().get(i).copied().unwrap_or(0)
}

fn escape_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    let next = i.saturating_add(1);
    if byte_at(ctx.src, i) != b'\\' || next >= ctx.src.len() {
        return None;
    }
    let c = byte_at(ctx.src, next);
    ESCAPABLE.contains(&c).then(|| {
        Token::Text(
            ctx.src
                .get(next..next.saturating_add(1))
                .unwrap_or_default(),
            next.saturating_add(1),
        )
    })
}

fn code_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    if byte_at(ctx.src, i) != b'`' {
        return None;
    }
    let end = scan::code_span_end(ctx.src, i)?;
    let run = scan::run_length(ctx.src, i, b'`', 2);
    let value = ctx
        .src
        .get(i.saturating_add(run)..end.saturating_sub(run))?;
    Some(Token::Node(Inline::Code(value), end))
}

fn angle_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    if byte_at(ctx.src, i) != b'<' {
        return None;
    }
    if let Some((len, unix, style)) = timestamp(ctx.src, i) {
        let end = i.saturating_add(len);
        let raw = ctx.src.get(i..end)?;
        return Some(Token::Node(Inline::Timestamp { unix, style, raw }, end));
    }
    let (len, url) = scan::angle_url(ctx.src, i)?;
    let end = i.saturating_add(len);
    Some(Token::Node(
        Inline::Url {
            url,
            raw: ctx.src.get(i..end)?,
        },
        end,
    ))
}

/// `<t:-?\d{1,13}(:[tTdDfFR])?>` at `i`: its length, value and style.
fn timestamp(src: &str, i: usize) -> Option<(usize, i64, TimestampStyle)> {
    let rest = src.as_bytes().get(i..)?;
    let body = rest.strip_prefix(b"<t:")?;
    let neg = usize::from(body.first() == Some(&b'-'));
    let digits = body
        .get(neg..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits == 0 || digits > 13 {
        return None;
    }
    let num_end = neg.saturating_add(digits);
    let (style, tail) = match body.get(num_end..)? {
        [b'>', ..] => (TimestampStyle::ShortDateTime, 1),
        [b':', s, b'>', ..] => (style_of(*s)?, 3),
        _ => return None,
    };
    let number = std::str::from_utf8(body.get(..num_end)?)
        .ok()?
        .parse::<i64>()
        .ok()?;
    if number.unsigned_abs() > MAX_TIMESTAMP.unsigned_abs() {
        return None;
    }
    Some((
        3_usize.saturating_add(num_end).saturating_add(tail),
        number,
        style,
    ))
}

fn style_of(b: u8) -> Option<TimestampStyle> {
    Some(match b {
        b't' => TimestampStyle::ShortTime,
        b'T' => TimestampStyle::LongTime,
        b'd' => TimestampStyle::ShortDate,
        b'D' => TimestampStyle::LongDate,
        b'f' => TimestampStyle::ShortDateTime,
        b'F' => TimestampStyle::LongDateTime,
        b'R' => TimestampStyle::Relative,
        _ => return None,
    })
}

/// A bare URL is opaque: its underscores and asterisks are address.
fn url_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    let u = scan::url_end(ctx.src, i);
    (u > i).then(|| Token::Text(ctx.src.get(i..u).unwrap_or_default(), u))
}

fn link_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    if ctx.depth >= MAX_DEPTH || byte_at(ctx.src, i) != b'[' {
        return None;
    }
    let close = *ctx.brackets.get(&i)?;
    let open_paren = close.saturating_add(1);
    if byte_at(ctx.src, open_paren) != b'(' {
        return None;
    }
    let url_close = *ctx.parens.get(&open_paren)?;
    let url = js::trim(ctx.src.get(close.saturating_add(2)..url_close)?);
    if url.is_empty() || url.chars().any(js::is_space) {
        return None;
    }
    let text = ctx.src.get(i.saturating_add(1)..close)?;
    if text.is_empty() {
        return None;
    }
    let end = url_close.saturating_add(1);
    Some(Token::Node(
        Inline::Link {
            url,
            raw: ctx.src.get(i..end)?,
            children: parse_at(text, ctx.depth.saturating_add(1), ctx.cut),
        },
        end,
    ))
}

fn styled_token<'a>(ctx: &mut Ctx<'a>, i: usize) -> Option<Token<'a>> {
    if ctx.depth >= MAX_DEPTH {
        return None;
    }
    let d = scan::match_delim(ctx.src, i)?;
    let inner_start = i.saturating_add(d.marker.len());
    let close = scan::scan_close(ctx.src, inner_start, d, &mut ctx.memo)?;
    if close <= inner_start {
        return None;
    }
    let children = parse_at(
        ctx.src.get(inner_start..close)?,
        ctx.depth.saturating_add(1),
        ctx.cut,
    );
    let mut styles = d.styles.iter().rev();
    let innermost = *styles.next()?;
    let mut node = Inline::Styled {
        style: innermost,
        children,
    };
    for &style in styles {
        node = Inline::Styled {
            style,
            children: vec![node],
        };
    }
    Some(Token::Node(node, close.saturating_add(d.marker.len())))
}

/// The `||` at `i` of a cut text that opens nothing here.
fn open_token<'a>(ctx: &Ctx<'a>, i: usize) -> Option<Token<'a>> {
    (ctx.cut && ctx.src.get(i..)?.starts_with("||"))
        .then(|| Token::Node(Inline::Open, i.saturating_add(2)))
}
