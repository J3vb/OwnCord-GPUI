//! A list in a box that is as high as its rows, up to a limit. A few rows are
//! all built, because they decide how high the box is. Rows that are sure to
//! fill it are built only while they are in view.

use std::cell::Cell;
use std::hash::Hash;

use gpui::{App, ListOffset, Point, ScrollHandle, Window, point, px};

use crate::VirtualRows;

/// The rows once they fill the box.
#[derive(Debug)]
pub struct CappedRows<K> {
    rows: VirtualRows<K>,
    /// Whether they filled it at the last draw; `None` before the first.
    filled: Cell<Option<bool>>,
}

impl<K: Eq + Hash> Default for CappedRows<K> {
    fn default() -> Self {
        Self {
            rows: VirtualRows::new(),
            filled: Cell::new(None),
        }
    }
}

impl<K: Eq + Hash> CappedRows<K> {
    /// The virtual list of the rows `keys` when they `fill` the box, for a
    /// box at its full height. `None` for a box with every row in it as a
    /// child, which scrolls with `scroll`. The reader stays where they are
    /// when one takes the place of the other. Called at each draw.
    pub fn in_view(
        &self,
        fill: bool,
        keys: impl FnOnce() -> Vec<K>,
        scroll: &ScrollHandle,
        window: &Window,
        cx: &App,
    ) -> Option<&VirtualRows<K>> {
        let list = self.rows.list();
        let before = self.filled.replace(Some(fill));
        if !fill {
            if before == Some(true) {
                let y = list.scroll_px_offset_for_scrollbar().y;
                scroll.set_offset(point(px(0.), y));
                self.rows.sync_focusable(Vec::new(), cx);
            }
            return None;
        }
        self.rows.sync_focusable(keys(), cx);
        if before == Some(false) {
            let (item_ix, top) = scroll.logical_scroll_top();
            list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: (-top).max(px(0.)),
            });
        }
        self.rows.follow_keyboard(window, cx);
        Some(&self.rows)
    }

    /// Scrolls as little as shows row `ix`.
    pub fn reveal(&self, ix: usize, scroll: &ScrollHandle) {
        if self.filled.get() == Some(true) {
            self.rows.list().scroll_to_reveal_item(ix);
        } else {
            scroll.scroll_to_item(ix);
        }
    }

    /// Goes to the first row.
    pub fn to_start(&self, scroll: &ScrollHandle) {
        scroll.set_offset(Point::default());
        self.rows.list().scroll_to(ListOffset::default());
    }

    /// For a draw without rows, which has no box: the next ones start at the
    /// first.
    pub fn none(&self, scroll: &ScrollHandle, cx: &App) {
        if self.filled.take().is_some() {
            scroll.set_offset(Point::default());
            self.rows.sync_focusable(Vec::new(), cx);
        }
    }
}
