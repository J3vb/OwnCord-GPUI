//! The message markup parser: the current client's grammar and renderer
//! decisions, ported so a message reads the same in both clients (parity is
//! checked against a corpus generated from the client, `tests/corpus`).
//!
//! Stages, as in the client: the inbound cap, code fences, blocks (quotes
//! nest two deep), inline markup, then the reference tokens of each text run.
//! Linear in the input: no backtracking regex, nesting capped, closer
//! searches memoised.

mod blocks;
mod inline;
pub(crate) mod js;
pub(crate) mod scan;
mod tokens;

use crate::link::is_openable;
use crate::rich::{
    Block, BlockKind, HeadingLevel, Link, LinkForm, ListMarker, RichText, RichTextParts, Run,
    RunKind, Style, TextRange,
};
use blocks::{ProseBlock, Segment};
use inline::Inline;
use owncord_proto::{RoleId, UserId};
use scan::InlineStyle;
use std::sync::Arc;
use tokens::Piece;

/// The most UTF-16 code units of message text the parser reads (the current
/// client's `MAX_INBOUND_TEXT_UNITS`: four times what a server stores).
pub const MAX_INBOUND_UNITS: usize = 32_000;

/// Parses message text into a [`RichText`]. Total: input the grammar cannot
/// hold within the caps comes back as plain text.
pub fn parse(text: &str) -> RichText {
    let bounded = bound_inbound(text);
    try_parse(&bounded).unwrap_or_else(|| RichText::plain(&bounded))
}

/// The parse of already bounded text; `None` past the [`RichText`] caps.
/// Public for the fuzz target only.
#[doc(hidden)]
pub fn try_parse(bounded: &str) -> Option<RichText> {
    let mut b = Builder::default();
    for segment in blocks::segments(bounded) {
        match segment {
            Segment::Code { text, lang } => {
                b.start_block(
                    BlockKind::CodeBlock {
                        language: lang.map(Arc::from),
                    },
                    0,
                );
                b.push(text, Style::CODE, RunKind::Text, &Overlay::NONE);
            }
            Segment::Prose(prose) => b.prose(&prose, 0),
        }
    }
    b.finish()
}

/// `boundInboundText`: the first [`MAX_INBOUND_UNITS`] units plus an
/// ellipsis, never splitting a character.
fn bound_inbound(text: &str) -> std::borrow::Cow<'_, str> {
    if text.len() <= MAX_INBOUND_UNITS || js::utf16_len(text) <= MAX_INBOUND_UNITS {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut units = 0_usize;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        units = units.saturating_add(c.len_utf16());
        if units > MAX_INBOUND_UNITS {
            break;
        }
        end = i.saturating_add(c.len_utf8());
    }
    let mut cut = text.get(..end).unwrap_or_default().to_owned();
    cut.push('\u{2026}');
    std::borrow::Cow::Owned(cut)
}

/// Link and spoiler context while lowering inline nodes.
#[derive(Clone, Copy)]
struct Overlay {
    style: Style,
    link: Option<u32>,
    spoiler: Option<u32>,
    /// Inside a masked link, where an invite chip stays text.
    masked: bool,
}

impl Overlay {
    const NONE: Self = Self {
        style: Style::NONE,
        link: None,
        spoiler: None,
        masked: false,
    };
}

#[derive(Default)]
struct Builder {
    text: String,
    runs: Vec<Run>,
    blocks: Vec<Block>,
    links: Vec<Link>,
    spoilers: u32,
    overflow: bool,
}

impl Builder {
    fn start_block(&mut self, kind: BlockKind, quote_depth: u8) {
        let at = u32::try_from(self.runs.len()).unwrap_or(u32::MAX);
        if let Some(last) = self.blocks.last_mut() {
            last.end_run = at;
        }
        self.blocks.push(Block {
            kind,
            quote_depth,
            first_run: at,
            end_run: at,
        });
    }

    fn push(&mut self, text: &str, style: Style, kind: RunKind, o: &Overlay) {
        if text.is_empty() && kind == RunKind::Text {
            return;
        }
        let Ok(start) = u32::try_from(self.text.len()) else {
            self.overflow = true;
            return;
        };
        self.text.push_str(text);
        let end = u32::try_from(self.text.len()).unwrap_or(u32::MAX);
        // Adjacent plain text with the same overlays is one run; code spans
        // stay one run each.
        let in_block = self
            .blocks
            .last()
            .is_some_and(|b| (b.first_run as usize) < self.runs.len());
        if let Some(last) = self.runs.last_mut()
            && in_block
            && kind == RunKind::Text
            && last.kind == RunKind::Text
            && !style.contains(Style::CODE)
            && last.style == style
            && last.link == o.link
            && last.spoiler == o.spoiler
        {
            last.range.end = end;
            return;
        }
        self.runs.push(Run {
            range: TextRange { start, end },
            style,
            kind,
            link: o.link,
            spoiler: o.spoiler,
        });
    }

    fn finish(mut self) -> Option<RichText> {
        let at = u32::try_from(self.runs.len()).ok()?;
        if let Some(last) = self.blocks.last_mut() {
            last.end_run = at;
        }
        if self.overflow {
            return None;
        }
        RichText::new(RichTextParts {
            text: self.text,
            runs: self.runs,
            blocks: self.blocks,
            links: self.links,
            spoiler_count: self.spoilers,
        })
        .ok()
    }

    /// `renderParsedBlocks` and `renderParsedList` (`contentBlocks.ts`).
    fn prose(&mut self, blocks: &[ProseBlock], quote: u8) {
        for block in blocks {
            match block {
                ProseBlock::Quote(inner) => self.prose(inner, quote.saturating_add(1)),
                ProseBlock::Paragraph(t) => self.inline_block(BlockKind::Paragraph, quote, t),
                ProseBlock::Subtext(t) => self.inline_block(BlockKind::Subtext, quote, t),
                ProseBlock::Heading(level, t) => {
                    let level = match level {
                        1 => HeadingLevel::H1,
                        2 => HeadingLevel::H2,
                        _ => HeadingLevel::H3,
                    };
                    self.inline_block(BlockKind::Heading(level), quote, t);
                }
                ProseBlock::List {
                    ordered,
                    start,
                    items,
                } => {
                    let mut root = 0_u32;
                    let mut sub: Option<(bool, u32)> = None;
                    for item in items {
                        let (marker, level) = if item.level == 1 && root > 0 {
                            let (sub_ordered, count) = sub.get_or_insert((item.ordered, 0));
                            *count = count.saturating_add(1);
                            let marker = if *sub_ordered {
                                ListMarker::Number(*count)
                            } else {
                                ListMarker::Bullet
                            };
                            (marker, 1)
                        } else {
                            sub = None;
                            let marker = if *ordered {
                                ListMarker::Number(start.saturating_add(root))
                            } else {
                                ListMarker::Bullet
                            };
                            root = root.saturating_add(1);
                            (marker, 0)
                        };
                        self.inline_block(BlockKind::ListItem { marker, level }, quote, &item.text);
                    }
                }
            }
        }
    }

    fn inline_block(&mut self, kind: BlockKind, quote: u8, text: &str) {
        self.start_block(kind, quote);
        let nodes = inline::parse_inline(text);
        self.inline(&nodes, &Overlay::NONE);
    }

    /// Where the run, link and spoiler lists stand.
    fn mark(&self) -> (usize, usize, u32) {
        (self.runs.len(), self.links.len(), self.spoilers)
    }

    /// Takes back a link or spoiler whose content drew nothing (an empty code
    /// span: the client draws an empty, invisible element there).
    fn drop_if_empty(&mut self, (runs, links, spoilers): (usize, usize, u32)) {
        if self.runs.len() == runs {
            self.links.truncate(links);
            self.spoilers = spoilers;
        }
    }

    fn new_link(&mut self, target: &str, form: LinkForm, parent: Option<u32>) -> Option<u32> {
        let id = u32::try_from(self.links.len()).ok()?;
        self.links.push(Link {
            target: Arc::from(target),
            form,
            parent,
        });
        Some(id)
    }

    /// `appendInline` (`contentInline.ts`).
    fn inline(&mut self, nodes: &[Inline<'_>], o: &Overlay) {
        for node in nodes {
            match node {
                Inline::Text(t) => self.text_run(t, o),
                Inline::Code(t) => self.push(t, o.style | Style::CODE, RunKind::Text, o),
                Inline::Link { url, raw, children } => {
                    if starts_with_http(url) && is_openable(url) {
                        let mark = self.mark();
                        let link = self.new_link(url, LinkForm::Masked, o.link);
                        self.inline(
                            children,
                            &Overlay {
                                link,
                                masked: true,
                                ..*o
                            },
                        );
                        self.drop_if_empty(mark);
                    } else {
                        self.push(raw, o.style, RunKind::Text, o);
                    }
                }
                Inline::Url { url, raw } => {
                    if is_openable(url) {
                        let link = self.new_link(url, LinkForm::Angle, o.link);
                        self.push(url, o.style, RunKind::Text, &Overlay { link, ..*o });
                    } else {
                        self.push(raw, o.style, RunKind::Text, o);
                    }
                }
                Inline::Timestamp { unix, style, raw } => {
                    self.push(
                        raw,
                        o.style,
                        RunKind::Timestamp {
                            unix: *unix,
                            style: *style,
                        },
                        o,
                    );
                }
                Inline::Styled {
                    style: InlineStyle::Spoiler,
                    children,
                } => {
                    // A spoiler inside a spoiler is uncovered with its outer
                    // one: an overlay holds one spoiler, and a nested id would
                    // split the outer spoiler in two.
                    if o.spoiler.is_some() {
                        self.inline(children, o);
                        continue;
                    }
                    let mark = self.mark();
                    let spoiler = Some(self.spoilers);
                    self.spoilers = self.spoilers.saturating_add(1);
                    self.inline(children, &Overlay { spoiler, ..*o });
                    self.drop_if_empty(mark);
                }
                Inline::Styled { style, children } => {
                    let add = match style {
                        InlineStyle::Strong => Style::STRONG,
                        InlineStyle::Em => Style::EM,
                        InlineStyle::Underline => Style::UNDERLINE,
                        InlineStyle::Strike => Style::STRIKE,
                        // Handled by the arm above.
                        InlineStyle::Spoiler => Style::NONE,
                    };
                    self.inline(
                        children,
                        &Overlay {
                            style: o.style | add,
                            ..*o
                        },
                    );
                }
            }
        }
    }

    /// `renderMentions` and `renderMentionSegment`: bare URLs and references.
    fn text_run(&mut self, text: &str, o: &Overlay) {
        let mut pieces = Vec::new();
        tokens::split_text(text, is_openable, &mut |s, e, p| pieces.push((s, e, p)));
        for (start, end, piece) in pieces {
            let t = text.get(start..end).unwrap_or_default();
            let kind = match piece {
                Piece::Text => RunKind::Text,
                Piece::Url => {
                    let link = self.new_link(t, LinkForm::Bare, o.link);
                    self.push(t, o.style, RunKind::Text, &Overlay { link, ..*o });
                    continue;
                }
                Piece::MessageLink(channel, message) => RunKind::MessageLink { channel, message },
                // An invite chip inside a masked link is put back as text.
                Piece::InviteLink { .. } if o.masked => RunKind::Text,
                Piece::InviteLink { code, host } => RunKind::InviteLink {
                    code: Arc::from(code),
                    host: host.map(Arc::from),
                },
                Piece::User(id) => RunKind::UserMention(id.parse().ok().and_then(UserId::new)),
                Piece::Role(id) => RunKind::RoleMention(id.parse().ok().and_then(RoleId::new)),
                Piece::Name(name) => match name.to_lowercase().as_str() {
                    "everyone" => RunKind::Everyone,
                    "here" => RunKind::Here,
                    _ => RunKind::NameMention(Arc::from(name)),
                },
                Piece::Channel(name) => RunKind::ChannelName(Arc::from(name)),
                Piece::Emoji(code) => RunKind::CustomEmoji {
                    shortcode: Arc::from(code),
                },
            };
            self.push(t, o.style, kind, o);
        }
    }
}

/// `/^https?:\/\//i`.
fn starts_with_http(url: &str) -> bool {
    scan::url_start_len(url, 0).is_some()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::time::{Duration, Instant};

    const TOKENS: &[&str] = &[
        "**",
        "*",
        "_",
        "__",
        "~~",
        "||",
        "`",
        "```",
        "\\",
        "[",
        "](",
        ")",
        "<",
        ">",
        "<t:1:R>",
        "https://a.example/x_y",
        "<https://c.example>",
        "@bob",
        "<@5>",
        "#general",
        ":wave:",
        "owncord://message/1/2",
        "owncord://invite/abc",
        "\n",
        "> ",
        ">>> ",
        "# ",
        "-# ",
        "- ",
        "  - ",
        "1. ",
        " ",
        "a",
        "é",
        "日本",
        "😀",
        "\r",
    ];

    fn token_text() -> impl Strategy<Value = String> {
        prop::collection::vec(prop::sample::select(TOKENS), 0..200).prop_map(|v| v.concat())
    }

    proptest! {
        #[test]
        fn server_sized_messages_never_fall_back(input in token_text()) {
            // A message a server stores (4,000 characters) fits the caps.
            let bounded = bound_inbound(&input);
            prop_assert!(try_parse(&bounded).is_some());
        }

        #[test]
        fn any_text_parses(input in any::<String>()) {
            let r = parse(&input);
            prop_assert!(r.text().len() <= input.len().max(1) * 4 + 3);
        }
    }

    #[test]
    fn inbound_text_is_capped_on_a_char_boundary() {
        let long = "x".repeat(40_000);
        assert_eq!(
            parse(&long).text(),
            format!("{}\u{2026}", "x".repeat(32_000))
        );
        let emoji = format!("a{}", "😀".repeat(16_000));
        let cut = parse(&emoji);
        assert_eq!(cut.text(), format!("a{}\u{2026}", "😀".repeat(15_999)));
        assert_eq!(parse("short").text(), "short");
    }

    #[test]
    fn a_nested_spoiler_joins_its_outer_one() {
        let r = try_parse("````````````||[)](`)||[||`||").expect("parses");
        assert_eq!(r.text(), "[)](`)[`");
        assert_eq!(r.spoiler_count(), 1);
        assert!(r.runs().iter().all(|run| run.spoiler.is_some()));
    }

    #[test]
    fn adversarial_input_stays_fast() {
        let cases = [
            "*".repeat(32_000),
            "[".repeat(16_000) + &"](".repeat(8_000),
            "**a ".repeat(8_000),
            "_a ".repeat(10_000),
            "||x ".repeat(8_000),
            "`".repeat(32_000),
            "<t:".repeat(10_000),
            "https://a.example/".repeat(1_700),
            "> ".repeat(16_000),
            "- a\n  - b\n".repeat(2_600),
            "@a ".repeat(10_000),
            "*a _b ~~c ||d `e [f](g ".repeat(1_400),
        ];
        for input in cases {
            let started = Instant::now();
            let _ = parse(&input);
            // Debug builds on a slow CI runner; release is far faster.
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "{:?}...",
                &input[..20]
            );
        }
    }
}
