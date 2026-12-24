//! Paging in a window that is full. It lets go of rows at one end for a page
//! at the other, so with both ends near the reader (most rows are folded
//! away) the two would take turns: then only the reader's way counts.

use std::ops::Range;

use gpui::{Context, ScrollEvent, Window, px};
use owncord_client::types::HISTORY_ROWS;

use super::{MessageList, PAGE_AHEAD_ROWS, Page, Viewport};

/// Rows from an end within which a page at the other end brings the reader
/// back to asking there: the page let go of, and the rows asked ahead.
const NEAR_ROWS: usize = 100 + PAGE_AHEAD_ROWS;

impl MessageList {
    /// Whether the window is full, and both its ends are near the rows
    /// `shown`, which are worked out only when it matters.
    pub(super) fn torn(&self, shown: impl FnOnce() -> Range<usize>) -> bool {
        let count = self.items.row_count();
        if self.items.len() == count || count < HISTORY_ROWS {
            return false;
        }
        let shown = shown();
        shown.start < NEAR_ROWS && shown.end + NEAR_ROWS > count
    }

    /// The rows in view (outside the scroll handler).
    pub(super) fn rows_in_view(&self) -> Range<usize> {
        let (count, top) = (self.items.len(), self.list.logical_scroll_top().item_ix);
        // At its end the list names that as its top, also when all rows fit;
        // the last one is in view for sure.
        if top >= count {
            let last = count.saturating_sub(1);
            let first = if self.near_oldest() { 0 } else { last };
            return self.items.row(first)..self.items.row_count();
        }
        // One not measured yet may well be in view.
        let below = |ix: &usize| self.list.item_is_below_viewport(*ix) == Some(true);
        let end = (top..count).find(below).unwrap_or(count);
        self.items.row(top)..self.items.row(end)
    }

    /// The reader goes `towards` older or newer rows. Rows that all fit do
    /// not scroll, so this is all there is to go by.
    pub(super) fn turn_page(&mut self, towards: Page, cx: &mut Context<Self>) {
        if self.items.row_count() < HISTORY_ROWS {
            return;
        }
        let view = Viewport {
            top: self.rows_in_view().start,
            torn: true,
            ..self.viewport()
        };
        self.check_edges(view, Some(towards), cx);
    }

    pub(super) fn wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = ev.delta.pixel_delta(window.line_height()).y;
        if dy > px(0.) {
            self.turn_page(Page::Older, cx);
        } else if dy < px(0.) {
            self.turn_page(Page::Newer, cx);
        }
    }
}
