//! The scroll bar of the message list (design UI-176).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, Context, Div, ListOffset, ListState, Pixels, Point, Size, point, px};
use gpui_kit::component::scroll::ScrollbarHandle;

use super::{MessageList, Page};
use crate::scroll_bar::{Bar, scroll_bar};

/// The list as its bar sees it. Rows that were never in reach have no height
/// yet, so the bar gets shorter as older messages come into view.
#[derive(Clone)]
struct Rows {
    list: ListState,
    /// The space below the last row.
    padding: Pixels,
    /// Whether the list may be left at its very end: deep in history it
    /// would stay there as pages arrive below, and ask for the next one.
    may_end: bool,
    /// Set when the bar moved the list, to where it went.
    moved: Rc<Cell<Option<Page>>>,
}

impl Rows {
    fn end(&self) -> Pixels {
        self.list.max_offset_for_scrollbar().y + self.padding
    }
}

impl ScrollbarHandle for Rows {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        // A list that follows its tail names the end of its rows as its top.
        let end = self.end();
        let top = if self.list.is_following_tail() {
            end
        } else {
            (-self.list.scroll_px_offset_for_scrollbar().y).min(end)
        };
        point(px(0.), -top)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let last = if self.may_end {
            self.end()
        } else {
            self.end() - px(2.)
        };
        let up = offset.y > self.offset().y;
        self.moved
            .set(Some(if up { Page::Older } else { Page::Newer }));
        self.list
            .set_offset_from_scrollbar(point(px(0.), offset.y.max(-last.max(px(0.)))));
        // By height the top is the first row that has one.
        if offset.y >= px(0.) && last > px(0.) {
            self.list.scroll_to(ListOffset::default());
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let mut size = self.list.viewport_bounds().size;
        size.height += self.end();
        size
    }

    fn start_drag(&self) {
        self.list.scrollbar_drag_started();
    }

    fn end_drag(&self) {
        self.list.scrollbar_drag_ended();
    }
}

impl MessageList {
    pub(super) fn scroll_bar(&self) -> Div {
        let rows = Rows {
            list: self.list.clone(),
            padding: self.list_padding(),
            may_end: self.attached,
            moved: Rc::clone(&self.bar_moved),
        };
        scroll_bar("messages-bar", &rows, Bar::Page)
    }

    /// Takes in that the reader moved the list with the bar.
    pub(super) fn follow_bar(&mut self, cx: &mut Context<Self>) {
        if let Some(towards) = self.bar_moved.take() {
            self.to_end = false;
            self.check_edges(self.viewport(), Some(towards), cx);
        }
    }
}
