//! Port of `splitCodeFences` and `parseBlocks` in
//! `Client/src/lib/text/markdown.ts` and of `parseMessageContent` in
//! `Client/src/features/messaging/content/contentParse.ts` (J3vb/OwnCord,
//! AGPL-3.0). Block markers count only at the start of a line.

use super::js;

/// Quotes hold blocks; a quote inside a quote holds one paragraph.
const MAX_BLOCK_DEPTH: usize = 2;

#[derive(Debug, PartialEq)]
pub(crate) enum Segment<'a> {
    Prose(Vec<ProseBlock>),
    Code {
        text: &'a str,
        lang: Option<&'a str>,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) struct ListItem {
    pub(crate) text: String,
    pub(crate) level: u8,
    pub(crate) ordered: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum ProseBlock {
    Paragraph(String),
    Heading(u8, String),
    Subtext(String),
    Quote(Vec<ProseBlock>),
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItem>,
    },
}

/// The message as segments: prose and fenced code.
pub(crate) fn segments(content: &str) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    for piece in split_code_fences(content) {
        match piece {
            Piece::Code { text, lang } => out.push(Segment::Code { text, lang }),
            Piece::Prose(prose) => {
                // Blank lines hugging a fence are formatting, not content.
                let prose = prose.trim_start_matches('\n').trim_end_matches('\n');
                if !js::trim(prose).is_empty() {
                    out.push(Segment::Prose(parse_blocks_into(prose, 0)));
                }
            }
        }
    }
    out
}

enum Piece<'a> {
    Prose(&'a str),
    Code {
        text: &'a str,
        lang: Option<&'a str>,
    },
}

const FENCE: &str = "```";

/// `^[A-Za-z][\w+#-]{0,19}$`.
fn is_lang_tag(tag: &str) -> bool {
    let b = tag.as_bytes();
    b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.len() <= 20
        && b.iter()
            .skip(1)
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'#' | b'-'))
}

fn split_code_fences(content: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < content.len() {
        let rest = content.get(i..).unwrap_or_default();
        let Some(open) = rest.find(FENCE).map(|k| i.saturating_add(k)) else {
            break;
        };
        let after = open.saturating_add(FENCE.len());
        let Some(close) = content
            .get(after..)
            .and_then(|r| r.find(FENCE))
            .map(|k| after.saturating_add(k))
        else {
            break;
        };
        if open > i {
            out.push(Piece::Prose(content.get(i..open).unwrap_or_default()));
        }
        let inner = content.get(after..close).unwrap_or_default();
        let tag = match inner.find('\n') {
            Some(nl) if nl > 0 => Some((nl, js::trim(inner.get(..nl).unwrap_or_default()))),
            _ => None,
        };
        match tag {
            Some((nl, tag)) if !tag.is_empty() && is_lang_tag(tag) => out.push(Piece::Code {
                text: js::trim_end(inner.get(nl.saturating_add(1)..).unwrap_or_default()),
                lang: Some(tag),
            }),
            _ => out.push(Piece::Code {
                text: js::trim(inner),
                lang: None,
            }),
        }
        i = close.saturating_add(FENCE.len());
    }
    if i < content.len() {
        out.push(Piece::Prose(content.get(i..).unwrap_or_default()));
    }
    out
}

fn parse_blocks_into(text: &str, depth: usize) -> Vec<ProseBlock> {
    parse_blocks(text)
        .into_iter()
        .map(|block| match block {
            Raw::Quote(inner) if depth.saturating_add(1) >= MAX_BLOCK_DEPTH => {
                ProseBlock::Quote(vec![ProseBlock::Paragraph(inner)])
            }
            Raw::Quote(inner) => {
                ProseBlock::Quote(parse_blocks_into(&inner, depth.saturating_add(1)))
            }
            Raw::Block(b) => b,
        })
        .collect()
}

enum Raw {
    Quote(String),
    Block(ProseBlock),
}

/// The rest of `line` after `prefix`, when a JavaScript `.*$` matches it.
fn after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.strip_prefix(prefix)
        .filter(|rest| js::dot_matches_all(rest))
}

/// `^>>> ?(.*)$`.
fn quote_all(line: &str) -> Option<&str> {
    after(line, ">>>").map(|r| r.strip_prefix(' ').unwrap_or(r))
}

/// `^> ?(.*)$`.
fn quote(line: &str) -> Option<&str> {
    after(line, ">").map(|r| r.strip_prefix(' ').unwrap_or(r))
}

/// ` +(.*)$` after a marker: the text after the spaces.
fn spaced(rest: &str) -> Option<&str> {
    rest.starts_with(' ').then(|| rest.trim_start_matches(' '))
}

/// `^-# +(.*)$`.
fn subtext(line: &str) -> Option<&str> {
    after(line, "-#").and_then(spaced)
}

/// `^(#{1,3}) +(.*)$`.
fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let level = u8::try_from(hashes).ok()?;
    after(line, line.get(..hashes)?)
        .and_then(spaced)
        .map(|t| (level, t))
}

/// `^( *)([-*]) +(.*)$` or `^( *)(\d{1,9})[.)] +(.*)$`: the item and, when
/// ordered, its number.
fn list_item(line: &str) -> Option<(ListItem, Option<u32>)> {
    if !js::dot_matches_all(line) {
        return None;
    }
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    let rest = line.get(indent..)?;
    let level = u8::from(indent >= 2);
    if let Some(text) = rest.strip_prefix(['-', '*']).and_then(spaced) {
        return Some((
            ListItem {
                text: text.to_owned(),
                level,
                ordered: false,
            },
            None,
        ));
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=9).contains(&digits) {
        return None;
    }
    let text = rest
        .get(digits..)?
        .strip_prefix(['.', ')'])
        .and_then(spaced)?;
    let number = rest.get(..digits)?.parse().ok()?;
    Some((
        ListItem {
            text: text.to_owned(),
            level,
            ordered: true,
        },
        Some(number),
    ))
}

/// Whether `line` is a quote, a heading, small text or an item of a list.
pub(crate) fn starts_block(line: &str) -> bool {
    quote(line).is_some()
        || subtext(line).is_some()
        || heading(line).is_some()
        || list_item(line).is_some()
}

fn parse_blocks(text: &str) -> Vec<Raw> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Raw>| {
        if !para.is_empty() {
            out.push(Raw::Block(ProseBlock::Paragraph(para.join("\n"))));
            para.clear();
        }
    };
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        if let Some(first) = quote_all(line) {
            flush(&mut para, &mut out);
            let mut rest = vec![first];
            rest.extend(lines.get(i.saturating_add(1)..).unwrap_or_default());
            out.push(Raw::Quote(rest.join("\n")));
            return out;
        }
        if let Some(first) = quote(line) {
            flush(&mut para, &mut out);
            let mut collected = vec![first];
            while let Some(next) = lines.get(i.saturating_add(1)).and_then(|l| quote(l)) {
                collected.push(next);
                i = i.saturating_add(1);
            }
            out.push(Raw::Quote(collected.join("\n")));
        } else if let Some(t) = subtext(line) {
            flush(&mut para, &mut out);
            out.push(Raw::Block(ProseBlock::Subtext(t.to_owned())));
        } else if let Some((level, t)) = heading(line) {
            flush(&mut para, &mut out);
            out.push(Raw::Block(ProseBlock::Heading(level, t.to_owned())));
        } else if let Some((item, number)) = list_item(line) {
            flush(&mut para, &mut out);
            let ordered = item.ordered;
            let start = if ordered { number.unwrap_or(1) } else { 1 };
            let mut items = vec![item];
            while let Some((next, _)) = lines.get(i.saturating_add(1)).and_then(|l| list_item(l)) {
                // A list ends when the marker style changes at the top level.
                if next.level == 0 && next.ordered != ordered {
                    break;
                }
                items.push(next);
                i = i.saturating_add(1);
            }
            out.push(Raw::Block(ProseBlock::List {
                ordered,
                start,
                items,
            }));
        } else {
            para.push(line);
        }
        i = i.saturating_add(1);
    }
    flush(&mut para, &mut out);
    out
}
