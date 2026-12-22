//! A virtual list over rows that have an identity: a change splices only the
//! rows that differ, and the reader stays on the row they were looking at.

use std::cell::RefCell;

use gpui::{ListAlignment, ListOffset, ListState, px};

/// How far past the top row to look for one that is still there.
const ANCHOR_SEARCH: usize = 32;

pub(crate) struct VirtualRows<K> {
    list: ListState,
    keys: RefCell<Vec<K>>,
}

impl<K: PartialEq> VirtualRows<K> {
    pub(crate) fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            keys: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn list(&self) -> ListState {
        self.list.clone()
    }

    /// Takes the rows as they are now.
    pub(crate) fn sync(&self, keys: Vec<K>) {
        let mut old = self.keys.borrow_mut();
        if *old == keys {
            return;
        }
        let prefix = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
        let shorter = old.len().min(keys.len()) - prefix;
        let suffix = (old.iter().rev().zip(keys.iter().rev()))
            .take(shorter)
            .take_while(|(a, b)| a == b)
            .count();
        let top = self.list.logical_scroll_top();
        let at_start = top.item_ix == 0 && top.offset_in_item == px(0.);
        let anchor = (!at_start)
            .then(|| {
                let below = old.iter().skip(top.item_ix).take(ANCHOR_SEARCH);
                below.enumerate().find_map(|(down, key)| {
                    let at = keys.iter().position(|k| k == key)?;
                    Some(at.saturating_sub(down))
                })
            })
            .flatten();
        self.list
            .splice(prefix..old.len() - suffix, keys.len() - prefix - suffix);
        if let Some(item_ix) = anchor {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: top.offset_in_item,
            });
        }
        *old = keys;
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ListOffset, px};

    use super::VirtualRows;

    fn scrolled(rows: &VirtualRows<u32>, item_ix: usize) {
        rows.list().scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(7.),
        });
    }

    fn top(rows: &VirtualRows<u32>) -> (usize, f32) {
        let top = rows.list().logical_scroll_top();
        (top.item_ix, top.offset_in_item.into())
    }

    #[test]
    fn a_row_coming_or_going_above_keeps_the_reader_in_place() {
        let rows = VirtualRows::new();
        rows.sync((0..100).collect());
        scrolled(&rows, 50);
        // One row leaves above the reader and one arrives below.
        let mut next: Vec<u32> = (0..100).filter(|n| *n != 10).collect();
        next.push(200);
        rows.sync(next);
        assert_eq!(rows.list().item_count(), 100);
        assert_eq!(top(&rows), (49, 7.));
    }

    #[test]
    fn a_top_row_that_left_hands_over_to_the_one_below_it() {
        let rows = VirtualRows::new();
        rows.sync((0..100).collect());
        scrolled(&rows, 50);
        rows.sync((0..100).filter(|n| *n != 50 && *n != 3).collect());
        // Row 51 was one below the top and stays one below it.
        assert_eq!(top(&rows), (48, 7.));
    }

    #[test]
    fn a_list_at_its_start_stays_there() {
        let rows = VirtualRows::new();
        rows.sync((0..10).collect());
        rows.sync((100..103).chain(0..10).collect());
        assert_eq!(rows.list().item_count(), 13);
        assert_eq!(top(&rows), (0, 0.));
    }
}
