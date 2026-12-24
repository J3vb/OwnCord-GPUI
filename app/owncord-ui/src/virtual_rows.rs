//! A virtual list over rows that have an identity: a change splices only the
//! rows that differ, and the reader stays on the row they were looking at.

mod keyboard;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use gpui::{FocusHandle, ListAlignment, ListOffset, ListState, Pixels, px};

pub(crate) use keyboard::bring_edge;

/// How far past the top row to look for one that is still there.
const ANCHOR_SEARCH: usize = 32;
/// The height of a row while none was laid out, for the scroll bar.
const USUAL_ROW: Pixels = px(40.);

/// The rows and their list.
pub struct VirtualRows<K> {
    list: ListState,
    keys: RefCell<Vec<K>>,
    /// What holds the keyboard's place in each row; none for rows that only
    /// the mouse uses.
    focus: RefCell<Rc<[FocusHandle]>>,
    /// The row the keyboard was in at the last draw.
    on: RefCell<Option<FocusHandle>>,
    /// Rows came that count as having no height until they are drawn.
    flat: Cell<bool>,
    /// The rows not drawn yet count as [`USUAL_ROW`] high.
    usual: Cell<bool>,
}

impl<K> std::fmt::Debug for VirtualRows<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualRows").finish_non_exhaustive()
    }
}

impl<K: Eq + Hash> Default for VirtualRows<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash> VirtualRows<K> {
    /// No rows yet.
    pub fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            keys: RefCell::new(Vec::new()),
            focus: RefCell::new(Rc::default()),
            on: RefCell::new(None),
            flat: Cell::new(false),
            usual: Cell::new(false),
        }
    }

    /// The list to draw.
    pub fn list(&self) -> ListState {
        self.list.clone()
    }

    /// Takes the rows as they are now. Only rows that came, left or moved
    /// are spliced, so the others keep their measured heights.
    pub fn sync(&self, keys: Vec<K>) {
        self.splice(keys, None);
        self.guess_heights();
    }

    /// Rows never drawn count as high as those in view are on average. Else
    /// the wheel stops at the first of them, however far it was turned.
    fn guess_heights(&self) {
        if !self.flat.get() {
            return;
        }
        let list = &self.list;
        let from = list.logical_scroll_top().item_ix;
        let mut drawn = (from..list.item_count()).map_while(|ix| list.bounds_for_item(ix));
        let Some(first) = drawn.next() else {
            self.list().with_uniform_item_height(USUAL_ROW);
            self.usual.set(true);
            return;
        };
        let (count, bottom) = drawn.fold((1, first.bottom()), |(n, _), b| (n + 1, b.bottom()));
        if self.usual.take() {
            self.forget_heights(from + count..list.item_count());
            self.forget_heights(0..from);
        }
        self.list()
            .with_uniform_item_height((bottom - first.top()) / count as f32);
        self.flat.set(false);
    }

    /// The list keeps the first height it was told of a row until the row is
    /// drawn, or comes anew.
    fn forget_heights(&self, rows: Range<usize>) {
        if rows.is_empty() {
            return;
        }
        let focus = self.focus.borrow();
        let same = rows.clone().map(|ix| focus.get(ix).cloned());
        self.list.splice_focusable(rows, same);
    }

    fn splice(&self, keys: Vec<K>, new_focus: Option<&dyn Fn() -> FocusHandle>) {
        let mut old = self.keys.borrow_mut();
        if *old == keys {
            return;
        }
        let kept = unmoved(&old, &keys);
        let top = self.list.logical_scroll_top();
        let at_start = top.item_ix == 0 && top.offset_in_item == px(0.);
        let anchor = if at_start {
            Some(ListOffset::default())
        } else {
            let below = kept.iter().skip_while(|(was, _)| *was < top.item_ix);
            below
                .take_while(|(was, _)| *was < top.item_ix + ANCHOR_SEARCH)
                .next()
                .map(|&(was, now)| ListOffset {
                    item_ix: now.saturating_sub(was - top.item_ix),
                    offset_in_item: top.offset_in_item,
                })
        };
        if let Some(new) = new_focus {
            let mut focus = self.focus.borrow_mut();
            let mut now: Vec<Option<FocusHandle>> = vec![None; keys.len()];
            for &(was, at) in &kept {
                if let (Some(slot), Some(handle)) = (now.get_mut(at), focus.get(was)) {
                    *slot = Some(handle.clone());
                }
            }
            *focus = now.into_iter().map(|f| f.unwrap_or_else(new)).collect();
        }
        let focus = self.focus.borrow();
        // Back to front, so the earlier positions still hold.
        let (mut old_end, mut new_end) = (old.len(), keys.len());
        let ends = kept.iter().rev().map(|&(was, now)| (Some(was), Some(now)));
        for (was, now) in ends.chain([(None, None)]) {
            let old_from = was.map_or(0, |i| i + 1);
            let new_from = now.map_or(0, |i| i + 1);
            if old_from < old_end || new_from < new_end {
                let new = (new_from..new_end).map(|ix| focus.get(ix).cloned());
                self.list.splice_focusable(old_from..old_end, new);
                self.flat.set(true);
            }
            (old_end, new_end) = (was.unwrap_or(0), now.unwrap_or(0));
        }
        if let Some(offset) = anchor {
            self.list.scroll_to(offset);
        }
        *old = keys;
    }
}

/// The most rows that kept their order, as (old, new) positions.
fn unmoved<K: Eq + Hash>(old: &[K], new: &[K]) -> Vec<(usize, usize)> {
    let at: HashMap<&K, usize> = old.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let found: Vec<(usize, usize)> = (new.iter().enumerate())
        .filter_map(|(now, k)| Some((*at.get(k)?, now)))
        .collect();
    // Longest increasing run of old positions: `tails[n]` ends the best run
    // of length n + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut before = vec![None; found.len()];
    for (i, &(was, _)) in found.iter().enumerate() {
        let n = tails.partition_point(|&t| found[t].0 < was);
        before[i] = n.checked_sub(1).map(|p| tails[p]);
        match tails.get_mut(n) {
            Some(tail) => *tail = i,
            None => tails.push(i),
        }
    }
    let last = tails.last().copied();
    let mut run: Vec<_> = std::iter::successors(last, |&i| before[i])
        .map(|i| found[i])
        .collect();
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use gpui::{
        App, Context, IntoElement, ListOffset, ListState, Render, Styled as _, TestAppContext,
        VisualTestContext, Window, div, list, px, size,
    };

    use super::{VirtualRows, unmoved};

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
        // A wheel event back to the top leaves an anchor on row 0.
        rows.list().scroll_to(ListOffset::default());
        rows.sync((100..103).chain(0..10).collect());
        assert_eq!(rows.list().item_count(), 13);
        assert_eq!(top(&rows), (0, 0.));
    }

    #[test]
    fn rows_that_all_left_come_back_from_the_start() {
        let rows = VirtualRows::new();
        rows.sync((0..10).collect());
        scrolled(&rows, 3);
        rows.sync(Vec::new());
        rows.sync((0..1000).collect());
        assert_eq!(top(&rows), (0, 0.));
    }

    #[test]
    fn a_top_row_that_moved_leaves_the_reader_where_they_were() {
        let rows = VirtualRows::new();
        rows.sync((0..100).collect());
        scrolled(&rows, 50);
        let mut next: Vec<u32> = (0..100).filter(|n| *n != 50).collect();
        next.push(50);
        rows.sync(next);
        assert_eq!(top(&rows), (49, 7.));
    }

    #[test]
    fn only_the_rows_that_moved_are_spliced() {
        let old: Vec<u32> = (0..10).collect();
        let new = [0, 1, 9, 2, 3, 4, 6, 7, 8, 5];
        let kept: Vec<u32> = unmoved(&old, &new).iter().map(|&(i, _)| old[i]).collect();
        assert_eq!(kept, [0, 1, 2, 3, 4, 6, 7, 8]);
    }

    struct Drawn(ListState);

    impl Render for Drawn {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let row = |_, _: &mut Window, _: &mut App| div().h(px(20.)).w_full().into_any_element();
            list(self.0.clone(), row).size_full()
        }
    }

    /// Rows not drawn since they were spliced or the width changed still
    /// count towards a fast wheel.
    #[gpui::test]
    fn a_fast_wheel_after_a_move_or_a_resize_goes_only_that_far(cx: &mut TestAppContext) {
        let rows = VirtualRows::new();
        rows.sync((0..1000).collect());
        let (view, cx) = cx.add_window_view(|_, _| Drawn(rows.list()));
        cx.simulate_resize(size(px(300.), px(400.)));
        let wheel = |by: f32, cx: &mut VisualTestContext| {
            rows.list().scroll_by(px(by));
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            rows.list().logical_scroll_top().item_ix
        };
        for _ in 0..50 {
            wheel(200., cx);
        }
        assert_eq!(wheel(0., cx), 500);

        let mut keys: Vec<u32> = (0..1000).filter(|n| *n != 5).collect();
        keys.insert(900, 5);
        rows.sync(keys);
        assert_eq!(wheel(0., cx), 499);
        assert_eq!(wheel(-400., cx), 479);

        cx.simulate_resize(size(px(320.), px(400.)));
        assert_eq!(wheel(0., cx), 479);
        assert_eq!(wheel(-400., cx), 459);
    }
}
