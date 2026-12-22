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
    /// The URL as written (http or https; never opened without the link
    /// policy). Links the policy refuses are not links: the parser keeps
    /// their source as text.
    pub target: Arc<str>,
    /// How it was written.
    pub form: LinkForm,
    /// The link this one is written inside (`[[a](u)](v)`), if any.
    pub parent: Option<u32>,
}

/// What a run is; the variant carries what it refers to. Resolution (names
/// for ids and names, emoji images, channel and message chips) is the
/// renderer's, against the live stores (REN-4). A name, emoji or link that
/// does not resolve shows the run text; an id mention that does not resolve
/// shows the unknown-user or deleted-role label.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunKind {
    /// Plain text.
    Text,
    /// `<@id>`; `None` for an id no user can have (skip the lookup and show
    /// the unknown-user label).
    UserMention(Option<UserId>),
    /// `<@&id>`; `None` for an id no role can have (skip the lookup and show
    /// the deleted-role label).
    RoleMention(Option<RoleId>),
    /// `@name`: the typed name without the `@`, which may end in `.` or `-`
    /// the name does not have.
    NameMention(Arc<str>),
    /// `@everyone` (any letter case). Drawn as a mention only when the
    /// server marked the message as mentioning everyone (its sender had the
    /// permission); otherwise it is the run text.
    Everyone,
    /// `@here` (any letter case), gated like [`RunKind::Everyone`].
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
    InviteLink {
        /// The invite code, decoded.
        code: Arc<str>,
        /// The server the link names, if any.
        host: Option<Arc<str>>,
    },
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
    /// together; ids count from 0 below [`RichText::spoiler_count`]. The
    /// grammar has no spoiler inside a spoiler.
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

/// The marker of a list item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListMarker {
    /// A bullet.
    Bullet,
    /// A number.
    Number(u32),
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
    /// One list item, as displayed: an indented first item shows at level
    /// 0, a nested run of items takes its marker style from its first item
    /// and counts from 1, and only the top level starts at the typed number.
    ListItem {
        /// The marker shown before the item.
        marker: ListMarker,
        /// Nesting, 0 or 1 ([`MAX_LIST_LEVEL`]).
        level: u8,
    },
    /// A fenced code block: plain `CODE` runs, no overlays, never quoted.
    CodeBlock {
        /// The fence's language tag, if any.
        language: Option<Arc<str>>,
    },
}

/// A block and the runs it owns: `runs` indexes [`RichText::runs`].
///
/// Quotes are not blocks: consecutive blocks with the same `quote_depth` sit
/// in one quote bar (`> quote`, `>>> quote`), and a depth of 2 is a quote
/// inside a quote.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Block {
    /// What the block is.
    pub kind: BlockKind,
    /// Quote nesting, 0 to [`MAX_QUOTE_DEPTH`].
    pub quote_depth: u8,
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
    /// A run names a link or spoiler that does not exist, out of order of
    /// first appearance, split across blocks or interrupted.
    #[error("run {0} has an invalid link or spoiler")]
    BadOverlay(usize),
    /// A link nobody uses, or whose parent is not an earlier link.
    #[error("link {0} is unused or has an invalid parent")]
    BadLink(usize),
    /// A code block holding anything but plain `CODE` runs, or quoted.
    #[error("code block {0} holds styled or linked runs, or is quoted")]
    BadCodeBlock(usize),
    /// More runs or blocks than the caps, or text longer than `u32`.
    #[error("too many runs or blocks")]
    TooLarge,
}

/// The parts of a [`RichText`], before [`RichText::new`] checks them.
#[derive(Debug, Clone, Default)]
pub struct RichTextParts {
    /// The shared text buffer.
    pub text: String,
    /// Every run, in text order.
    pub runs: Vec<Run>,
    /// Every block, in order, covering every run once.
    pub blocks: Vec<Block>,
    /// Link targets that [`Run::link`] indexes.
    pub links: Vec<Link>,
    /// How many spoilers [`Run::spoiler`] numbers.
    pub spoiler_count: u32,
}

/// A parsed message: text, flat runs, blocks, link targets. One shared
/// allocation: cheap to clone, immutable once built.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RichText(Arc<Inner>);

#[derive(Debug, PartialEq, Eq, Hash)]
struct Inner {
    text: Box<str>,
    runs: Box<[Run]>,
    blocks: Box<[Block]>,
    links: Box<[Link]>,
    spoiler_count: u32,
}

/// Checks the overlay of one kind (links or spoilers): ids first appear in
/// order 0, 1, 2, ...; spoiler runs are contiguous and inside one block.
struct OverlayOrder {
    next: u32,
    open: Option<(u32, usize)>,
}

impl OverlayOrder {
    fn new() -> Self {
        Self {
            next: 0,
            open: None,
        }
    }

    /// `id` of run `run` in block `block`; `contiguous` for spoilers.
    fn see(&mut self, id: Option<u32>, block: usize, contiguous: bool) -> bool {
        let Some(id) = id else {
            if contiguous {
                self.open = None;
            }
            return true;
        };
        if id == self.next {
            self.next = self.next.saturating_add(1);
            self.open = Some((id, block));
            return true;
        }
        if !contiguous {
            return id < self.next;
        }
        let ok = self.open == Some((id, block));
        self.open = Some((id, block));
        ok
    }
}

impl RichText {
    /// Builds a value after checking every invariant, so one message has one
    /// form: runs in order, not overlapping, on char boundaries inside the
    /// text; blocks in order, covering every run exactly once, nesting within
    /// the grammar; link and spoiler ids numbered by first appearance, each
    /// spoiler contiguous inside one block, every link used; code blocks
    /// plain and unquoted; caps respected.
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
            prev_end = end;
        }
        let mut next_run = 0_u32;
        let mut link_order = OverlayOrder::new();
        let mut spoiler_order = OverlayOrder::new();
        let mut link_used = vec![false; links.len()];
        for (i, block) in blocks.iter().enumerate() {
            if block.first_run != next_run
                || block.end_run < block.first_run
                || block.end_run as usize > runs.len()
            {
                return Err(RichTextError::BadBlock(i));
            }
            let list_too_deep =
                matches!(block.kind, BlockKind::ListItem { level, .. } if level > MAX_LIST_LEVEL);
            if list_too_deep || block.quote_depth > MAX_QUOTE_DEPTH {
                return Err(RichTextError::TooDeep(i));
            }
            let span = runs
                .get(block.first_run as usize..block.end_run as usize)
                .unwrap_or_default();
            if matches!(block.kind, BlockKind::CodeBlock { .. })
                && (block.quote_depth != 0
                    || span.iter().any(|r| {
                        r.style != Style::CODE
                            || r.kind != RunKind::Text
                            || r.link.is_some()
                            || r.spoiler.is_some()
                    }))
            {
                return Err(RichTextError::BadCodeBlock(i));
            }
            for (k, run) in span.iter().enumerate() {
                let index = (block.first_run as usize).saturating_add(k);
                // Links are numbered in the order they open, which includes
                // a parent that holds no run of its own before its child.
                let mut link_ok = true;
                if let Some(l) = run.link {
                    let mut chain = Vec::new();
                    let mut cur = Some(l);
                    while let Some(c) = cur {
                        if chain.len() > links.len() {
                            link_ok = false;
                            break;
                        }
                        chain.push(c);
                        cur = links.get(c as usize).and_then(|x| x.parent);
                    }
                    for &c in chain.iter().rev() {
                        link_ok &= (c as usize) < links.len() && link_order.see(Some(c), i, false);
                        if let Some(u) = link_used.get_mut(c as usize) {
                            *u = true;
                        }
                    }
                }
                let spoiler_ok = run.spoiler.is_none_or(|s| s < spoiler_count)
                    && spoiler_order.see(run.spoiler, i, true);
                if !link_ok || !spoiler_ok {
                    return Err(RichTextError::BadOverlay(index));
                }
            }
            spoiler_order.open = None;
            next_run = block.end_run;
        }
        if next_run as usize != runs.len() {
            return Err(RichTextError::Orphan(next_run as usize));
        }
        for (i, link) in links.iter().enumerate() {
            let parent_ok = link.parent.is_none_or(|p| (p as usize) < i);
            if !parent_ok || !link_used.get(i).copied().unwrap_or(false) {
                return Err(RichTextError::BadLink(i));
            }
        }
        if spoiler_order.next != spoiler_count {
            return Err(RichTextError::BadOverlay(runs.len()));
        }
        Ok(Self(Arc::new(Inner {
            text: text.into_boxed_str(),
            runs: runs.into_boxed_slice(),
            blocks: blocks.into_boxed_slice(),
            links: links.into_boxed_slice(),
            spoiler_count,
        })))
    }

    /// Plain text as one paragraph with one unstyled run: what the parser
    /// falls back to for any input it does not model (parsers are total).
    pub fn plain(text: &str) -> Self {
        // A message is capped far below u32::MAX upstream; cut defensively.
        let mut end = text.len().min(u32::MAX as usize);
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        let text: Box<str> = Box::from(text.get(..end).unwrap_or_default());
        let end = u32::try_from(text.len()).unwrap_or(0);
        Self(Arc::new(Inner {
            text,
            runs: Box::new([Run {
                range: TextRange { start: 0, end },
                style: Style::NONE,
                kind: RunKind::Text,
                link: None,
                spoiler: None,
            }]),
            blocks: Box::new([Block {
                kind: BlockKind::Paragraph,
                quote_depth: 0,
                first_run: 0,
                end_run: 1,
            }]),
            links: Box::new([]),
            spoiler_count: 0,
        }))
    }

    /// A copy of the parts, for building a changed value through [`Self::new`].
    pub fn to_parts(&self) -> RichTextParts {
        RichTextParts {
            text: String::from(&*self.0.text),
            runs: self.0.runs.to_vec(),
            blocks: self.0.blocks.to_vec(),
            links: self.0.links.to_vec(),
            spoiler_count: self.0.spoiler_count,
        }
    }

    /// The shared text buffer.
    pub fn text(&self) -> &str {
        &self.0.text
    }

    /// Every run, in order.
    pub fn runs(&self) -> &[Run] {
        &self.0.runs
    }

    /// Every block, in order.
    pub fn blocks(&self) -> &[Block] {
        &self.0.blocks
    }

    /// Every link target, in the order the links open.
    pub fn links(&self) -> &[Link] {
        &self.0.links
    }

    /// The innermost link a run is part of, if any.
    pub fn run_link(&self, run: &Run) -> Option<&Link> {
        run.link.and_then(|l| self.0.links.get(l as usize))
    }

    /// How many spoilers the message has (ids `0..spoiler_count`).
    pub fn spoiler_count(&self) -> u32 {
        self.0.spoiler_count
    }

    /// The displayed text of a run (empty for a run of another value).
    pub fn run_text(&self, run: &Run) -> &str {
        self.0
            .text
            .get(run.range.start as usize..run.range.end as usize)
            .unwrap_or_default()
    }

    /// The message as one line of plain words (a list preview, a notice):
    /// each spoiler is `spoiler_label` (once per spoiler), any other run is
    /// what `shown` says or else its own text, blocks are joined by a space
    /// and whitespace is collapsed.
    pub fn one_line(&self, spoiler_label: &str, shown: impl Fn(&Run) -> Option<String>) -> String {
        let mut out = String::new();
        for block in self.blocks() {
            let mut spoiler = None;
            for run in self.block_runs(block) {
                if run.spoiler.is_none() {
                    match shown(run) {
                        Some(s) => out.push_str(&s),
                        None => out.push_str(self.run_text(run)),
                    }
                } else if spoiler != run.spoiler {
                    out.push_str(spoiler_label);
                }
                spoiler = run.spoiler;
            }
            out.push(' ');
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The runs of one block (empty for a block of another value).
    pub fn block_runs(&self, block: &Block) -> &[Run] {
        self.0
            .runs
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
            quote_depth: 0,
            first_run,
            end_run,
        }
    }

    fn parts(text: &str, runs: Vec<Run>, blocks: Vec<Block>) -> RichTextParts {
        RichTextParts {
            text: String::from(text),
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
                marker: ListMarker::Bullet,
                level: 2,
            },
            quote_depth: 0,
            first_run: 0,
            end_run: 1,
        };
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![deep])),
            Err(RichTextError::TooDeep(0))
        );
        let deep_quote = Block {
            quote_depth: MAX_QUOTE_DEPTH + 1,
            ..para(0, 1)
        };
        assert_eq!(
            RichText::new(parts("héllo", vec![run(0, 1)], vec![deep_quote])),
            Err(RichTextError::TooDeep(0))
        );
    }

    fn link(parent: Option<u32>) -> Link {
        Link {
            target: Arc::from("https://a.example"),
            form: LinkForm::Masked,
            parent,
        }
    }

    fn with(run: Run, link: Option<u32>, spoiler: Option<u32>) -> Run {
        Run {
            link,
            spoiler,
            ..run
        }
    }

    #[test]
    fn empty_blocks_and_quote_depth_jumps_are_valid() {
        let empty_quoted = Block {
            quote_depth: 2,
            ..para(0, 0)
        };
        let built = RichText::new(parts("a", vec![run(0, 1)], vec![empty_quoted, para(0, 1)]));
        assert!(built.is_ok());
    }

    #[test]
    fn links_are_numbered_used_and_nested() {
        let linked = with(run(0, 1), Some(0), None);
        assert_eq!(
            RichText::new(parts("ab", vec![linked.clone()], vec![para(0, 1)])),
            Err(RichTextError::BadOverlay(0)),
            "no such link"
        );
        let one = RichTextParts {
            links: vec![link(None)],
            ..parts("ab", vec![linked.clone()], vec![para(0, 1)])
        };
        let r = RichText::new(one).expect("valid");
        assert_eq!(
            r.run_link(&r.runs()[0]).map(|l| l.form),
            Some(LinkForm::Masked)
        );
        let unused = RichTextParts {
            links: vec![link(None), link(None)],
            ..parts("ab", vec![linked], vec![para(0, 1)])
        };
        assert_eq!(RichText::new(unused), Err(RichTextError::BadLink(1)));
        // [[a](u)](v): the outer link holds only the inner one.
        let nested = RichTextParts {
            links: vec![link(None), link(Some(0))],
            ..parts("ab", vec![with(run(0, 1), Some(1), None)], vec![para(0, 1)])
        };
        assert!(RichText::new(nested).is_ok());
        let backwards = RichTextParts {
            links: vec![link(None), link(None)],
            ..parts(
                "ab",
                vec![
                    with(run(0, 1), Some(1), None),
                    with(run(1, 2), Some(0), None),
                ],
                vec![para(0, 2)],
            )
        };
        assert_eq!(RichText::new(backwards), Err(RichTextError::BadOverlay(0)));
    }

    #[test]
    fn spoilers_are_numbered_and_contiguous() {
        let hidden = |r, s| with(r, None, Some(s));
        let counted = |runs, blocks, n| RichTextParts {
            spoiler_count: n,
            ..parts("abc", runs, blocks)
        };
        assert_eq!(
            RichText::new(counted(vec![hidden(run(0, 1), 0)], vec![para(0, 1)], 0)),
            Err(RichTextError::BadOverlay(0))
        );
        assert_eq!(
            RichText::new(counted(vec![hidden(run(0, 1), 0)], vec![para(0, 1)], 1))
                .map(|r| r.spoiler_count()),
            Ok(1)
        );
        let interrupted = vec![hidden(run(0, 1), 0), run(1, 2), hidden(run(2, 3), 0)];
        assert_eq!(
            RichText::new(counted(interrupted, vec![para(0, 3)], 1)),
            Err(RichTextError::BadOverlay(2))
        );
        let split = vec![hidden(run(0, 1), 0), hidden(run(1, 2), 0)];
        assert_eq!(
            RichText::new(counted(split, vec![para(0, 1), para(1, 2)], 1)),
            Err(RichTextError::BadOverlay(1))
        );
        let skipped = vec![hidden(run(0, 1), 1)];
        assert_eq!(
            RichText::new(counted(skipped, vec![para(0, 1)], 2)),
            Err(RichTextError::BadOverlay(0))
        );
        let adjacent = vec![hidden(run(0, 1), 0), hidden(run(1, 2), 1)];
        assert!(RichText::new(counted(adjacent, vec![para(0, 2)], 2)).is_ok());
    }

    #[test]
    fn code_blocks_hold_plain_code() {
        let code = |quote_depth| Block {
            kind: BlockKind::CodeBlock { language: None },
            quote_depth,
            first_run: 0,
            end_run: 1,
        };
        let code_run = Run {
            style: Style::CODE,
            ..run(0, 1)
        };
        assert!(RichText::new(parts("a", vec![code_run.clone()], vec![code(0)])).is_ok());
        assert_eq!(
            RichText::new(parts("a", vec![code_run], vec![code(1)])),
            Err(RichTextError::BadCodeBlock(0))
        );
        assert_eq!(
            RichText::new(parts("a", vec![run(0, 1)], vec![code(0)])),
            Err(RichTextError::BadCodeBlock(0))
        );
    }

    #[test]
    fn styles_combine() {
        let s = Style::STRONG | Style::CODE;
        assert!(s.contains(Style::STRONG));
        assert!(s.contains(Style::CODE));
        assert!(!s.contains(Style::EM));
    }
}
