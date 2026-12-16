//! The `RichText` AST (frozen interface, docs/architecture.md section 14
//! step 1): what a message means, not how it looks.
//!
//! Shape: one shared text buffer, a flat list of styled runs that index into
//! it, and a small list of blocks that each own a contiguous span of runs.
//! Flat runs keep layout and hit-testing linear and let the renderer build
//! one styled text per block without walking a tree.
//!
//! The grammar it represents is the current client's chat markup: inline
//! `**strong**`, `*em*`, `__underline__`, `~~strike~~`, `||spoiler||`,
//! `` `code` ``, links (`[text](url)`, bare and `<url>`), mentions (`<@id>`,
//! `<@&id>`, `<#id>`, `@everyone`, `@here`), custom emoji and `<t:unix:style>`
//! timestamps; blocks for paragraphs, headings 1-3, `-#` subtext, quotes,
//! list items (two levels) and fenced code. The parser (lane E) builds values
//! only through [`RichText::new`], which checks every invariant, so a
//! `RichText` in hand is always well-formed.
//!
//! Interface changes go through a separate, reviewed PR (section 14, phase 1).

use owncord_proto::{ChannelId, RoleId, UserId};
use std::sync::Arc;

/// Most runs one message may produce.
pub const MAX_RUNS: usize = 20_000;
/// Most blocks one message may produce.
pub const MAX_BLOCKS: usize = 4_000;
/// Deepest list nesting the grammar has (0 = top level).
pub const MAX_LIST_LEVEL: u8 = 1;

/// A byte range into [`RichText::text`]; both ends on char boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextRange {
    /// First byte.
    pub start: u32,
    /// One past the last byte.
    pub end: u32,
}

impl TextRange {
    /// Length in bytes (0 when malformed, which [`RichText::new`] refuses).
    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// Whether the range is empty.
    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// Inline style flags of a run; combine with `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style(u8);

impl Style {
    /// No style.
    pub const NONE: Self = Self(0);
    /// `**strong**`.
    pub const STRONG: Self = Self(1);
    /// `*em*` or `_em_`.
    pub const EM: Self = Self(1 << 1);
    /// `__underline__`.
    pub const UNDERLINE: Self = Self(1 << 2);
    /// `~~strike~~`.
    pub const STRIKE: Self = Self(1 << 3);
    /// `||spoiler||`: hidden until revealed.
    pub const SPOILER: Self = Self(1 << 4);
    /// Inline code or a code block line: monospace, no markup inside.
    pub const CODE: Self = Self(1 << 5);

    /// Whether every flag of `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The raw bits (for caching keys).
    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl std::ops::BitOr for Style {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// How a `<t:unix:style>` timestamp is shown (the current client's styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimestampStyle {
    /// `t`: short time.
    ShortTime,
    /// `T`: long time.
    LongTime,
    /// `d`: short date.
    ShortDate,
    /// `D`: long date.
    LongDate,
    /// `f` (default): short date and time.
    ShortDateTime,
    /// `F`: long date and time.
    LongDateTime,
    /// `R`: relative ("in 3 days").
    Relative,
}

/// How a link was written; decides whether it may embed and whether the
/// shown text differs from the target (REN-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkForm {
    /// A bare URL in text.
    Bare,
    /// `<https://...>`: no embed, shown without brackets.
    Angle,
    /// `[text](url)`: the shown text is not the target; the real host is
    /// shown before opening unless the domain is trusted.
    Masked,
}

/// What a run is. The run's text is what is displayed; the variant carries
/// what it refers to. Resolution (names for ids, clickability of a link) is
/// the renderer's, by id and through the link policy (REN-3, REN-4).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunKind {
    /// Plain text.
    Text,
    /// A link to `target` (raw, unvalidated; never opened without the link
    /// policy).
    Link {
        /// The URL as written.
        target: Arc<str>,
        /// How it was written.
        form: LinkForm,
    },
    /// `<@id>`.
    UserMention(UserId),
    /// `<@&id>`.
    RoleMention(RoleId),
    /// `<#id>`.
    ChannelMention(ChannelId),
    /// `@everyone`.
    Everyone,
    /// `@here`.
    Here,
    /// A server's custom emoji.
    CustomEmoji {
        /// Emoji id as the server names it.
        id: Arc<str>,
        /// Emoji name (also the fallback text).
        name: Arc<str>,
        /// Animated image.
        animated: bool,
    },
    /// `<t:unix:style>`, shown in the reader's time zone.
    Timestamp {
        /// Unix seconds.
        unix: i64,
        /// Display style.
        style: TimestampStyle,
    },
}

/// One styled span of text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Run {
    /// The displayed text.
    pub range: TextRange,
    /// Inline style.
    pub style: Style,
    /// What the run is.
    pub kind: RunKind,
}

/// Heading levels `#`, `##`, `###`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeadingLevel {
    /// `#`.
    H1,
    /// `##`.
    H2,
    /// `###`.
    H3,
}

/// What a block is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlockKind {
    /// Ordinary text (may contain line breaks).
    Paragraph,
    /// `# heading`.
    Heading(HeadingLevel),
    /// `-# small text`: smaller, muted type.
    Subtext,
    /// `> quote` or `>>> quote`.
    Quote,
    /// One list item.
    ListItem {
        /// Numbered list.
        ordered: bool,
        /// The item's number when ordered.
        number: u32,
        /// Nesting, 0 or 1 ([`MAX_LIST_LEVEL`]).
        level: u8,
    },
    /// A fenced code block: its runs are `CODE` text.
    CodeBlock {
        /// The fence's language tag, if any.
        language: Option<Arc<str>>,
    },
}

/// A block and the runs it owns: `runs` indexes [`RichText::runs`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Block {
    /// What the block is.
    pub kind: BlockKind,
    /// First run index.
    pub first_run: u32,
    /// One past the last run index.
    pub end_run: u32,
}

/// Why a set of parts is not a valid [`RichText`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RichTextError {
    /// A run's range is outside the text, reversed or not on a char boundary.
    #[error("run {0} has an invalid text range")]
    BadRange(usize),
    /// Runs overlap or are out of order.
    #[error("run {0} starts before the previous run ends")]
    Unordered(usize),
    /// A block's run span is outside the run list, reversed, or overlaps the
    /// previous block.
    #[error("block {0} has an invalid run span")]
    BadBlock(usize),
    /// A run belongs to no block.
    #[error("run {0} belongs to no block")]
    Orphan(usize),
    /// A list level above [`MAX_LIST_LEVEL`].
    #[error("block {0} nests deeper than the grammar allows")]
    TooDeep(usize),
    /// More runs or blocks than the caps, or text longer than `u32`.
    #[error("too many runs or blocks")]
    TooLarge,
}

/// A parsed message: text, flat runs, blocks. Cheap to clone (the text is
/// shared); immutable once built.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RichText {
    text: Arc<str>,
    runs: Arc<[Run]>,
    blocks: Arc<[Block]>,
}

impl RichText {
    /// Builds a value after checking every invariant: runs in order, not
    /// overlapping, on char boundaries inside the text; blocks in order,
    /// covering every run exactly once; caps respected.
    pub fn new(text: Arc<str>, runs: Vec<Run>, blocks: Vec<Block>) -> Result<Self, RichTextError> {
        if runs.len() > MAX_RUNS || blocks.len() > MAX_BLOCKS || u32::try_from(text.len()).is_err()
        {
            return Err(RichTextError::TooLarge);
        }
        let mut prev_end = 0_u32;
        for (i, run) in runs.iter().enumerate() {
            let TextRange { start, end } = run.range;
            let on_boundaries =
                text.is_char_boundary(start as usize) && text.is_char_boundary(end as usize);
            if start > end || end as usize > text.len() || !on_boundaries {
                return Err(RichTextError::BadRange(i));
            }
            if start < prev_end {
                return Err(RichTextError::Unordered(i));
            }
            prev_end = end;
        }
        let mut next_run = 0_u32;
        for (i, block) in blocks.iter().enumerate() {
            if block.first_run != next_run
                || block.end_run < block.first_run
                || block.end_run as usize > runs.len()
            {
                return Err(RichTextError::BadBlock(i));
            }
            if let BlockKind::ListItem { level, .. } = block.kind
                && level > MAX_LIST_LEVEL
            {
                return Err(RichTextError::TooDeep(i));
            }
            next_run = block.end_run;
        }
        if next_run as usize != runs.len() {
            return Err(RichTextError::Orphan(next_run as usize));
        }
        Ok(Self {
            text,
            runs: runs.into(),
            blocks: blocks.into(),
        })
    }

    /// Plain text as one paragraph with one unstyled run: what the parser
    /// falls back to for any input it does not model (parsers are total).
    pub fn plain(text: &str) -> Self {
        // A message is capped far below u32::MAX upstream; cut defensively.
        let mut end = text.len().min(u32::MAX as usize);
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        let text: Arc<str> = Arc::from(text.get(..end).unwrap_or_default());
        let end = u32::try_from(text.len()).unwrap_or(0);
        Self {
            text,
            runs: Arc::from([Run {
                range: TextRange { start: 0, end },
                style: Style::NONE,
                kind: RunKind::Text,
            }]),
            blocks: Arc::from([Block {
                kind: BlockKind::Paragraph,
                first_run: 0,
                end_run: 1,
            }]),
        }
    }

    /// The shared text buffer.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Every run, in order.
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// Every block, in order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The displayed text of a run (empty for a run of another value).
    pub fn run_text(&self, run: &Run) -> &str {
        self.text
            .get(run.range.start as usize..run.range.end as usize)
            .unwrap_or_default()
    }

    /// The runs of one block (empty for a block of another value).
    pub fn block_runs(&self, block: &Block) -> &[Run] {
        self.runs
            .get(block.first_run as usize..block.end_run as usize)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(start: u32, end: u32) -> Run {
        Run {
            range: TextRange { start, end },
            style: Style::NONE,
            kind: RunKind::Text,
        }
    }

    fn para(first_run: u32, end_run: u32) -> Block {
        Block {
            kind: BlockKind::Paragraph,
            first_run,
            end_run,
        }
    }

    #[test]
    fn plain_is_one_paragraph() {
        let r = RichText::plain("héllo\nworld");
        assert_eq!(r.blocks().len(), 1);
        assert_eq!(r.runs().len(), 1);
        assert_eq!(r.run_text(&r.runs()[0]), "héllo\nworld");
        assert_eq!(r.block_runs(&r.blocks()[0]).len(), 1);
    }

    #[test]
    fn new_checks_invariants() {
        let text: Arc<str> = Arc::from("héllo");
        let ok = RichText::new(text.clone(), vec![run(0, 1), run(1, 6)], vec![para(0, 2)]);
        assert!(ok.is_ok());
        assert_eq!(
            RichText::new(text.clone(), vec![run(0, 2)], vec![para(0, 1)]),
            Err(RichTextError::BadRange(0)),
            "inside a two-byte char"
        );
        assert_eq!(
            RichText::new(text.clone(), vec![run(0, 9)], vec![para(0, 1)]),
            Err(RichTextError::BadRange(0))
        );
        assert_eq!(
            RichText::new(text.clone(), vec![run(1, 3), run(0, 1)], vec![para(0, 2)]),
            Err(RichTextError::Unordered(1))
        );
        assert_eq!(
            RichText::new(text.clone(), vec![run(0, 1)], vec![]),
            Err(RichTextError::Orphan(0))
        );
        assert_eq!(
            RichText::new(text.clone(), vec![run(0, 1)], vec![para(0, 2)]),
            Err(RichTextError::BadBlock(0))
        );
        let deep = Block {
            kind: BlockKind::ListItem {
                ordered: false,
                number: 0,
                level: 2,
            },
            first_run: 0,
            end_run: 1,
        };
        assert_eq!(
            RichText::new(text, vec![run(0, 1)], vec![deep]),
            Err(RichTextError::TooDeep(0))
        );
    }

    #[test]
    fn styles_combine() {
        let s = Style::STRONG | Style::SPOILER;
        assert!(s.contains(Style::STRONG));
        assert!(s.contains(Style::SPOILER));
        assert!(!s.contains(Style::CODE));
    }
}
