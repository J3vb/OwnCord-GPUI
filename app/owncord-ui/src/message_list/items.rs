//! The list's items: one for each row of the window that takes room. Rows
//! folded away under a run's line have none, so a run costs the list one item
//! however many messages are in it.

use std::ops::Range;
use std::rc::Rc;

use owncord_client::types::MessageKey;
use owncord_viewmodel::{Fold, ListChange, MessageWindow};

/// The rows and items as of the last applied batch: between a window change
/// and its batch the window's indices no longer match the list's.
#[derive(Debug, Default)]
pub(super) struct Items {
    /// The window's rows, folded ones too.
    rows: Vec<MessageKey>,
    /// The row of each item.
    at: Rc<[usize]>,
}

impl Items {
    pub(super) fn of(w: &MessageWindow) -> Self {
        let rows = w.rows();
        Self {
            rows: rows.iter().map(|r| r.row.key).collect(),
            at: (0..rows.len())
                .filter(|&row| w.fold_at(row) != Fold::Hidden)
                .collect(),
        }
    }

    /// The row of each item.
    pub(super) fn rows(&self) -> Rc<[usize]> {
        Rc::clone(&self.at)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.at.len()
    }

    /// How many rows the window held.
    pub(super) fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The row of `item`, or the end of the rows.
    pub(super) fn row(&self, item: usize) -> usize {
        self.at.get(item).copied().unwrap_or(self.rows.len())
    }

    /// The item row `row` is in or folded under.
    pub(super) fn holding(&self, row: usize) -> usize {
        self.at.partition_point(|&at| at <= row).saturating_sub(1)
    }

    /// The message of each item.
    pub(super) fn keys(&self) -> impl Iterator<Item = MessageKey> {
        self.at
            .iter()
            .filter_map(|&row| self.rows.get(row))
            .copied()
    }

    pub(super) fn key(&self, item: usize) -> Option<MessageKey> {
        self.rows.get(*self.at.get(item)?).copied()
    }

    /// The item of `key`; `None` for a folded message too.
    pub(super) fn position(&self, key: MessageKey) -> Option<usize> {
        self.keys().position(|k| k == key)
    }

    /// The item `key` is in or folded under, when it is held.
    pub(super) fn containing(&self, key: MessageKey) -> Option<usize> {
        let row = self.rows.iter().position(|k| *k == key)?;
        Some(self.holding(row))
    }

    /// The newest message `item` stands for: the last one folded under it.
    pub(super) fn newest_of(&self, item: usize) -> Option<MessageKey> {
        let next = self.row(item.checked_add(1)?);
        self.rows.get(next.checked_sub(1)?).copied()
    }

    /// `changes` of the window's rows, which made `self` of `old`, as changes
    /// of the items.
    pub(super) fn changes(&self, old: &Self, changes: Vec<ListChange>) -> Vec<ListChange> {
        let none_folded = |i: &Self| i.at.len() == i.rows.len();
        if none_folded(self) && none_folded(old) {
            return changes;
        }
        let mut has = old.with_item();
        let mut out = Vec::with_capacity(changes.len());
        for change in changes {
            out.push(match change {
                ListChange::Splice { range, count } => {
                    let items = items_of(&has, &range);
                    let end = range.end.min(has.len());
                    // Whether the new ones have an item is settled below.
                    let new = std::iter::repeat_n(true, count);
                    has.splice(range.start.min(end)..end, new);
                    ListChange::Splice {
                        range: items,
                        count,
                    }
                }
                ListChange::Changed { range } => ListChange::Changed {
                    range: items_of(&has, &range),
                },
                ListChange::Reset { count } => {
                    has = vec![true; count];
                    ListChange::Reset { count }
                }
            });
        }
        // From the end, so the earlier positions still hold.
        let want = self.with_item();
        let mut end = want.len().min(has.len());
        while let Some(last) = end.checked_sub(1) {
            let of = |ix: usize| (has.get(ix).copied(), want.get(ix).copied());
            let kind = of(last);
            let start = (0..last).rev().take_while(|&ix| of(ix) == kind).last();
            let rows = start.unwrap_or(last)..end;
            end = rows.start;
            if kind.0 != kind.1 {
                let count = if kind.1 == Some(true) { rows.len() } else { 0 };
                out.push(ListChange::Splice {
                    range: items_of(&has, &rows),
                    count,
                });
            }
        }
        out
    }

    /// Whether each row has an item.
    fn with_item(&self) -> Vec<bool> {
        let mut has = vec![false; self.rows.len()];
        for &row in &*self.at {
            if let Some(has) = has.get_mut(row) {
                *has = true;
            }
        }
        has
    }
}

/// The items of `rows`.
fn items_of(has: &[bool], rows: &Range<usize>) -> Range<usize> {
    let before = |row: usize| has.iter().take(row).filter(|has| **has).count();
    before(rows.start)..before(rows.end)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{
        ChannelId, Delta, DeltaKind, MessageId, MessageRow, Rev, SessionId, UserId, WindowKey,
    };
    use owncord_viewmodel::{TimeZone, fixtures};

    use super::*;

    const SPAM: i64 = 9;

    fn w() -> WindowKey {
        WindowKey(ChannelId::new(1).unwrap())
    }

    fn send(win: &mut MessageWindow, kind: DeltaKind) {
        win.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind,
        });
    }

    fn block(win: &mut MessageWindow, user: i64) {
        win.set_blocked(&[UserId::new(user).unwrap()]);
    }

    /// Numbers that look random and are the same in every run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, below: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005) + 1;
            usize::try_from(self.0 >> 40).unwrap() % below
        }

        fn rows(&mut self, ids: Range<i64>) -> Vec<Arc<MessageRow>> {
            let row = fixtures::messages(1, 1)[0].clone();
            ids.map(|id| {
                let mut row = (*row).clone();
                row.key = MessageKey::Server(MessageId::new(id).unwrap());
                let author = if self.roll(3) == 0 { 7 } else { SPAM };
                row.author = UserId::new(author).unwrap();
                Arc::new(row)
            })
            .collect()
        }
    }

    /// One change to the window, of those a conversation goes through.
    fn step(win: &mut MessageWindow, dice: &mut Dice, ids: &mut Range<i64>) {
        let keys: Vec<_> = win.rows().iter().map(|r| r.row.key).collect();
        let some = keys.get(dice.roll(keys.len().max(1))).copied();
        let more = i64::try_from(dice.roll(6)).unwrap() + 1;
        let window = w();
        match (dice.roll(8), some) {
            (0 | 1, Some(key)) => {
                win.toggle_run(key);
            }
            (2, Some(key)) => send(win, DeltaKind::MessageRemoved { window, key }),
            (3, _) => block(win, if dice.roll(2) == 0 { SPAM } else { 8 }),
            (4, _) => {
                let rows = dice.rows(ids.start - more..ids.start);
                ids.start -= more;
                send(win, DeltaKind::MessagesPrepended { window, rows });
            }
            (5, _) => {
                let keep = keys.len().min(4);
                let gone = dice.roll(keys.len() - keep + 1);
                let keys = keys[..gone].to_vec();
                send(win, DeltaKind::MessagesUnloaded { window, keys });
            }
            _ => {
                let rows = dice.rows(ids.end..ids.end + more);
                ids.end += more;
                send(win, DeltaKind::MessagesAppended { window, rows });
            }
        }
    }

    /// The items the list has after the changes are the rows that are not
    /// folded away, whatever happened between two batches, and one the
    /// changes do not name stands for the message it stood for.
    #[test]
    fn the_changes_lead_to_an_item_for_each_row_that_shows() {
        let mut dice = Dice(1);
        let mut win = MessageWindow::new(w(), TimeZone::UTC);
        block(&mut win, SPAM);
        let mut ids = 5_000..5_000;
        let mut old = Items::of(&win);
        let mut list: Vec<Option<MessageKey>> = Vec::new();
        let mut folded = 0;
        for _ in 0..2_000 {
            for _ in 0..=dice.roll(3) {
                step(&mut win, &mut dice, &mut ids);
            }
            let now = Items::of(&win);
            for change in now.changes(&old, win.take_changes()) {
                match change {
                    ListChange::Splice { range, count } => {
                        list.splice(range, std::iter::repeat_n(None, count));
                    }
                    ListChange::Changed { range } => {
                        assert!(range.end <= list.len(), "past the end");
                    }
                    ListChange::Reset { count } => list = vec![None; count],
                }
            }
            assert_eq!(list.len(), now.len());
            for (had, key) in list.iter_mut().zip(now.keys()) {
                assert_eq!(had.unwrap_or(key), key);
                *had = Some(key);
            }
            folded += now.row_count() - now.len();
            old = now;
        }
        assert!(folded > 2_000, "runs were folded: {folded}");
    }

    #[test]
    fn a_folded_run_is_one_item() {
        let mut win = MessageWindow::new(w(), TimeZone::UTC);
        block(&mut win, SPAM);
        let mut rows = fixtures::messages(1, 6).to_vec();
        for (n, row) in rows.iter_mut().enumerate() {
            let author = if (2..5).contains(&n) { SPAM } else { 7 };
            Arc::make_mut(row).author = UserId::new(author).unwrap();
        }
        let keys: Vec<_> = rows.iter().map(|r| r.key).collect();
        let window = w();
        send(&mut win, DeltaKind::MessagesAppended { window, rows });
        let items = Items::of(&win);
        assert_eq!(items.rows()[..], [0, 1, 2, 5]);
        assert_eq!(items.position(keys[3]), None, "folded away");
        assert_eq!((items.holding(4), items.holding(5)), (2, 3));
        assert_eq!(items.newest_of(2), Some(keys[4]), "all of the run");
        assert_eq!((items.row(3), items.row(4)), (5, 6), "then the end");
    }
}
