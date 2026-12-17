//! The `RichText` AST (frozen interface, docs/architecture.md section 14
//! step 1): what a message means, not how it looks.
//!
//! Shape: one shared text buffer, a flat list of styled runs that index into
//! it, a small list of blocks that each own a contiguous span of runs, and a
//! table of link targets. Flat runs keep layout and hit-testing linear and let
//! the renderer build one styled text per block without walking a tree.
//! Links and spoilers are overlays on runs (an index per run), not run kinds,
//! because a masked link's label and a spoiler hold styled text, code and
//! mentions like any other text.
//!
//! The grammar it represents is the current client's chat markup: inline
//! `**strong**`, `*em*`, `__underline__`, `~~strike~~`, `||spoiler||`,
//! `` `code` ``, links (`[text](url)`, bare and `<url>`), mentions (`<@id>`,
//! `<@&id>`, `@name`, `@everyone`, `@here`), `#channel` names, pasted message
//! and invite links, `:shortcode:` custom emoji and `<t:unix:style>`
//! timestamps; blocks for paragraphs, headings 1-3, `-#` subtext, quotes (two
//! levels, holding other blocks), list items (two levels) and fenced code. The
//! parser builds values only through [`RichText::new`], which checks every
//! invariant, so a `RichText` in hand is always well-formed.
//!
//! Interface changes go through a separate, reviewed PR (section 14, phase 1).

use owncord_proto::{ChannelId, MessageId, RoleId, UserId};
use std::sync::Arc;

/// Most runs one message may produce.
pub const MAX_RUNS: usize = 20_000;
/// Most blocks one message may produce.
pub const MAX_BLOCKS: usize = 4_000;
/// Deepest list nesting the grammar has (0 = top level).
pub const MAX_LIST_LEVEL: u8 = 1;
/// Deepest quote nesting the grammar has (0 = not quoted).
pub const MAX_QUOTE_DEPTH: u8 = 2;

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
    /// Inline code or a code block line: monospace, no markup inside.
    pub const CODE: Self = Self(1 << 4);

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

/// A link target, shared by every run of its label: [`Run::link`] indexes
/// [`RichText::links`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Link {
    /// The URL as written (raw; never opened without the link policy).
    pub target: Arc<str>,
    /// How it was written.
    pub form: LinkForm,
}

/// What a run is. The run's text is what is shown when the reference does not
/// resolve; the variant carries what it refers to. Resolution (names for ids
/// and names, emoji images, channel and message chips) is the renderer's,
/// against the live stores (REN-4).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunKind {
    /// Plain text.
    Text,
    /// `<@id>`; `None` for an id no user can have (shown as an unknown user).
    UserMention(Option<UserId>),
    /// `<@&id>`; `None` for an id no role can have (shown as a deleted role).
    RoleMention(Option<RoleId>),
    /// `@name`: the typed name without the `@`, which may end in `.` or `-`
    /// the name does not have.
    NameMention(Arc<str>),
    /// `@everyone` (any letter case).
    Everyone,
    /// `@here` (any letter case).
    Here,
    /// `#name`: a channel by name, without the `#`.
    ChannelName(Arc<str>),
    /// A pasted `owncord://message/<channel>/<message>` link.
    MessageLink {
        /// The channel.
        channel: ChannelId,
        /// The message.
        message: MessageId,
    },
    /// A pasted `owncord://invite/...` link (the run text is the link).
    InviteLink,
    /// `:shortcode:`: a server's custom emoji, by shortcode as typed.
    CustomEmoji {
        /// The shortcode without colons.
        shortcode: Arc<str>,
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
    /// The innermost link this run is part of, as an index into
    /// [`RichText::links`].
    pub link: Option<u32>,
    /// The spoiler this run is hidden under: runs with the same id reveal
    /// together; ids count from 0 below [`RichText::spoiler_count`].
    pub spoiler: Option<u32>,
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
///
/// Quotes are not blocks: consecutive blocks with the same `quote` depth sit
/// in one quote bar (`> quote`, `>>> quote`), and a depth of 2 is a quote
/// inside a quote.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Block {
    /// What the block is.
    pub kind: BlockKind,
    /// Quote nesting, 0 to [`MAX_QUOTE_DEPTH`].
    pub quote: u8,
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
    /// A list level above [`MAX_LIST_LEVEL`] or a quote depth above
    /// [`MAX_QUOTE_DEPTH`].
    #[error("block {0} nests deeper than the grammar allows")]
    TooDeep(usize),
    /// A run names a link or spoiler that does not exist.
    #[error("run {0} names a link or spoiler that does not exist")]
    BadOverlay(usize),
    /// More runs or blocks than the caps, or text longer than `u32`.
    #[error("too many runs or blocks")]
    TooLarge,
}

/// The parts of a [`RichText`], before [`RichText::new`] checks them.
#[derive(Debug, Clone, Default)]
pub struct RichTextParts {
    /// The shared text buffer.
    pub text: Arc<str>,
    /// Every run, in text order.
    pub runs: Vec<Run>,
    /// Every block, in order, covering every run once.
    pub blocks: Vec<Block>,
    /// Link targets that [`Run::link`] indexes.
    pub links: Vec<Link>,
    /// How many spoilers [`Run::spoiler`] numbers.
    pub spoiler_count: u32,
}

/// A parsed message: text, flat runs, blocks, link targets. Cheap to clone
/// (everything is shared); immutable once built.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RichText {
    text: Arc<str>,
    runs: Arc<[Run]>,
    blocks: Arc<[Block]>,
    links: Arc<[Link]>,
    spoiler_count: u32,
}

impl RichText {
    /// Builds a value after checking every invariant: runs in order, not
    /// overlapping, on char boundaries inside the text; blocks in order,
    /// covering every run exactly once, nesting within the grammar; every
    /// link and spoiler index in range; caps respected.
    pub fn new(parts: RichTextParts) -> Result<Self, RichTextError> {
        let RichTextParts {
            text,
            runs,
            blocks,
            links,
            spoiler_count,
        } = parts;
        if runs.len() > MAX_RUNS
            || blocks.len() > MAX_BLOCKS
            || links.len() > MAX_RUNS
            || spoiler_count as usize > MAX_RUNS
            || u32::try_from(text.len()).is_err()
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
            if run.link.is_some_and(|l| l as usize >= links.len())
                || run.spoiler.is_some_and(|s| s >= spoiler_count)
            {
                return Err(RichTextError::BadOverlay(i));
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
            let list_too_deep =
                matches!(block.kind, BlockKind::ListItem { level, .. } if level > MAX_LIST_LEVEL);
            if list_too_deep || block.quote > MAX_QUOTE_DEPTH {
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
            links: links.into(),
            spoiler_count,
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
                link: None,
                spoiler: None,
            }]),
            blocks: Arc::from([Block {
                kind: BlockKind::Paragraph,
                quote: 0,
                first_run: 0,
                end_run: 1,
            }]),
            links: Arc::from([]),
            spoiler_count: 0,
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

    /// A copy of the parts, for building a changed value through [`Self::new`].
    pub fn to_parts(&self) -> RichTextParts {
        RichTextParts {
            text: Arc::clone(&self.text),
            runs: self.runs.to_vec(),
            blocks: self.blocks.to_vec(),
            links: self.links.to_vec(),
            spoiler_count: self.spoiler_count,
        }
    }

    /// Every link target, in the order the links open.
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The link a run is part of, if any.
    pub fn run_link(&self, run: &Run) -> Option<&Link> {
        run.link.and_then(|l| self.links.get(l as usize))
    }

    /// How many spoilers the message has (ids `0..spoiler_count`).
    pub fn spoiler_count(&self) -> u32 {
        self.spoiler_count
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
            link: None,
            spoiler: None,
        }
    }

    fn para(first_run: u32, end_run: u32) -> Block {
        Block {
            kind: BlockKind::Paragraph,
            quote: 0,
            first_run,
            end_run,
        }
    }

    fn parts(text: &str, runs: Vec<Run>, blocks: Vec<Block>) -> RichTextParts {
        RichTextParts {
            text: Arc::from(text),
            runs,
            blocks,
            ..RichTextParts::default()
        }
    }

    #[test]
    fn plain_is_one_paragraph() {
        let r = RichText::plain("héllo\nworld");
        assert_eq!(r.blocks().len(), 1);
        assert_eq!(r.runs().len(), 1);
        assert_eq!(r.run_text(&r.runs()[0]), "héllo\nworld");
        assert_eq!(r.block_runs(&r.blocks()[0]).len(), 1);
        assert!(r.links().is_empty());
        assert_eq!(r.spoiler_count(), 0);
    }

    #[test]
    fn new_checks_invariants() {
        let ok = RichText::new(parts("héllo", vec![run(0, 1), run(1, 6)], vec![para(0, 2)]));
        assert!(ok.is_ok());
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 2)], vec![para(0, 1)])),
            Err(RichTextError::BadRange(0)),
            "inside a two-byte char"
        );
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 9)], vec![para(0, 1)])),
            Err(RichTextError::BadRange(0))
        );
        assert_eq!(
            RichText::new(parts("héllo", vec![run(1, 3), run(0, 1)], vec![para(0, 2)])),
            Err(RichTextError::Unordered(1))
        );
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![])),
            Err(RichTextError::Orphan(0))
        );
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![para(0, 2)])),
            Err(RichTextError::BadBlock(0))
        );
        let deep = Block {
            kind: BlockKind::ListItem {
                ordered: false,
                number: 0,
                level: 2,
            },
            quote: 0,
            first_run: 0,
            end_run: 1,
        };
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![deep])),
            Err(RichTextError::TooDeep(0))
        );
        let deep_quote = Block {
            quote: MAX_QUOTE_DEPTH + 1,
            ..para(0, 1)
        };
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![deep_quote])),
            Err(RichTextError::TooDeep(0))
        );
    }

    #[test]
    fn overlays_must_exist() {
        let linked = Run {
            link: Some(0),
            ..run(0, 1)
        };
        assert_eq!(
            RichText::new(parts("ab", vec![linked.clone()], vec![para(0, 1)])),
            Err(RichTextError::BadOverlay(0))
        );
        let with_link = RichTextParts {
            links: vec![Link {
                target: Arc::from("https://a.example"),
                form: LinkForm::Masked,
            }],
            ..parts("ab", vec![linked], vec![para(0, 1)])
        };
        let r = RichText::new(with_link).expect("valid");
        assert_eq!(
            r.run_link(&r.runs()[0]).map(|l| l.form),
            Some(LinkForm::Masked)
        );
        let hidden = Run {
            spoiler: Some(0),
            ..run(0, 1)
        };
        assert_eq!(
            RichText::new(parts("ab", vec![hidden.clone()], vec![para(0, 1)])),
            Err(RichTextError::BadOverlay(0))
        );
        let counted = RichTextParts {
            spoiler_count: 1,
            ..parts("ab", vec![hidden], vec![para(0, 1)])
        };
        assert_eq!(RichText::new(counted).map(|r| r.spoiler_count()), Ok(1));
    }

    #[test]
    fn styles_combine() {
        let s = Style::STRONG | Style::CODE;
        assert!(s.contains(Style::STRONG));
        assert!(s.contains(Style::CODE));
        assert!(!s.contains(Style::EM));
    }
}
