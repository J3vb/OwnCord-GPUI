//! The one way to build a [`RichText`]: its parts, what can be wrong with
//! them and the check of every invariant.

use std::sync::Arc;

use super::{
    Block, BlockKind, Link, MAX_BLOCKS, MAX_LIST_LEVEL, MAX_QUOTE_DEPTH, MAX_RUNS, RichText, Run,
    RunKind, Style, TextRange,
};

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

#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) struct Inner {
    pub(super) text: Box<str>,
    pub(super) runs: Box<[Run]>,
    pub(super) blocks: Box<[Block]>,
    pub(super) links: Box<[Link]>,
    pub(super) spoiler_count: u32,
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
}
