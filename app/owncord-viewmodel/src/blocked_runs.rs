//! The messages of blocked people in an open conversation: messages in a row
//! fold into one line that says how many there are, until the reader shows
//! them. The rows stay in the window, so paging, jumps and unread counts work
//! as for any other row; the list gives the folded ones no item.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/virtualItems.ts`.

use std::collections::HashSet;
use std::ops::Range;

use owncord_client::types::{MessageId, MessageKey, MessageRow, UserId};

use crate::message_window::{ListChange, MessageWindow};

/// How a row stands in a run of blocked people's messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// Drawn as itself.
    None,
    /// The first row of a run: the run's line, then the row when `open`.
    Head {
        /// Messages in the run.
        count: usize,
        /// The reader shows them.
        open: bool,
    },
    /// Folded away under its run's line.
    Hidden,
}

/// What folds in one window.
#[derive(Debug, Default)]
pub(crate) struct Folds {
    /// The blocked people, by id.
    blocked: Vec<UserId>,
    /// The first unseen message: a run never crosses the NEW line.
    line: Option<MessageId>,
    /// The messages the reader shows; a whole run or nothing of it.
    pub(crate) shown: HashSet<MessageKey>,
}

impl Folds {
    /// Rows the server wrote are records of the chat, not someone's words.
    pub(crate) fn takes(&self, row: &MessageRow) -> bool {
        row.kind.is_none() && self.blocked.binary_search(&row.author).is_ok()
    }
}

impl MessageWindow {
    /// How row `ix` is drawn.
    pub fn fold_at(&self, ix: usize) -> Fold {
        let Some(row) = self.rows.get(ix).filter(|r| r.blocked) else {
            return Fold::None;
        };
        let open = self.folds.shown.contains(&row.row.key);
        match (row.starts_run, open) {
            (true, open) => Fold::Head {
                count: self.run_from(ix).len(),
                open,
            },
            (false, true) => Fold::None,
            (false, false) => Fold::Hidden,
        }
    }

    /// The row that stands for row `ix`: the line of its run while it is
    /// folded away, else itself.
    pub fn drawn_row(&self, ix: usize) -> usize {
        match self.fold_at(ix) {
            Fold::Hidden => self.run_at(ix).start,
            _ => ix,
        }
    }

    /// The next row after `ix` that is drawn.
    pub fn next_drawn(&self, ix: usize) -> Option<usize> {
        (ix + 1..self.rows.len()).find(|i| self.fold_at(*i) != Fold::Hidden)
    }

    /// Whether `user`'s words are hidden here.
    pub fn is_blocked(&self, user: UserId) -> bool {
        self.folds.blocked.binary_search(&user).is_ok()
    }

    /// The people whose messages fold, sorted by id. Returns whether a
    /// loaded row changed.
    pub fn set_blocked(&mut self, users: &[UserId]) -> bool {
        if self.folds.blocked == users {
            return false;
        }
        self.folds.blocked = users.to_vec();
        let mut changed = false;
        for r in &mut self.rows {
            let blocked = self.folds.takes(&r.row);
            changed |= std::mem::replace(&mut r.blocked, blocked) != blocked;
        }
        if changed {
            let rows = &self.rows;
            let blocked = |k: &MessageKey| rows.iter().any(|r| r.blocked && r.row.key == *k);
            self.folds.shown.retain(blocked);
            self.regroup_all();
        }
        changed
    }

    /// The NEW line stands above `line`. Returns whether a run was split or
    /// joined.
    pub fn set_new_line(&mut self, line: Option<MessageId>) -> bool {
        if self.folds.line == line {
            return false;
        }
        self.folds.line = line;
        let changed = self.rows.iter().any(|r| r.blocked);
        if changed {
            self.regroup_all();
        }
        changed
    }

    /// Shows the run that starts with `head`, or folds it again.
    pub fn toggle_run(&mut self, head: MessageKey) -> bool {
        let Some(ix) = self.rows.iter().rposition(|r| r.row.key == head) else {
            return false;
        };
        let run = self.run_at(ix);
        if run.is_empty() {
            return false;
        }
        let open = !self.folds.shown.contains(&head);
        self.set_open(run, open);
        true
    }

    /// Shows the run `message` is folded into, for a jump to it.
    pub(crate) fn unfold(&mut self, message: MessageId) {
        let at = |r: &crate::WindowRow| r.row.server_id() == Some(message);
        if let Some(ix) = self.rows.iter().rposition(at)
            && self.fold_at(ix) != Fold::None
        {
            self.set_open(self.run_at(ix), true);
        }
    }

    /// Whether row `i` is the first of a run; `day`: it starts a day.
    pub(crate) fn opens_run(&self, i: usize, day: bool) -> bool {
        let Some(row) = self.rows.get(i).filter(|r| r.blocked) else {
            return false;
        };
        let prev = i.checked_sub(1).and_then(|p| self.rows.get(p));
        let new = self.folds.line.is_some() && self.folds.line == row.row.server_id();
        day || new || !prev.is_some_and(|p| p.blocked)
    }

    /// A run the reader shows took in new rows, or two runs became one:
    /// every row of a run with a shown one is shown.
    pub(crate) fn settle_folds(&mut self) {
        if self.folds.shown.is_empty() {
            return;
        }
        let mut ix = 0;
        while ix < self.rows.len() {
            let run = self.run_from(ix);
            if run.is_empty() {
                ix += 1;
                continue;
            }
            ix = run.end;
            let rows = self.rows.get(run.clone()).unwrap_or_default();
            let shown = |r: &crate::WindowRow| self.folds.shown.contains(&r.row.key);
            if rows.iter().any(shown) && !rows.iter().all(shown) {
                self.set_open(run, true);
            }
        }
    }

    fn set_open(&mut self, run: Range<usize>, open: bool) {
        for r in self.rows.get(run.clone()).unwrap_or_default() {
            if open {
                self.folds.shown.insert(r.row.key);
            } else {
                self.folds.shown.remove(&r.row.key);
            }
        }
        self.changes.push(ListChange::Changed { range: run });
    }

    /// The run that starts at row `ix`; empty when it is no blocked row.
    fn run_from(&self, ix: usize) -> Range<usize> {
        let rest = self.rows.get(ix..).unwrap_or_default();
        let Some(first) = rest.first().filter(|r| r.blocked) else {
            return ix..ix;
        };
        debug_assert!(first.blocked);
        let more = rest
            .iter()
            .skip(1)
            .take_while(|r| r.blocked && !r.starts_run)
            .count();
        ix..ix + 1 + more
    }

    /// The run row `ix` is in.
    fn run_at(&self, ix: usize) -> Range<usize> {
        let mut start = ix;
        while start > 0
            && self
                .rows
                .get(start)
                .is_some_and(|r| r.blocked && !r.starts_run)
        {
            start -= 1;
        }
        self.run_from(start)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jiff::tz::TimeZone;
    use owncord_client::types::{
        Byline, ChannelId, ChatMessageKind, Delta, DeltaKind, JumpLanding, MessageKind, Rev,
        RowState, SessionId, WindowKey, rich_of,
    };
    use proptest::prelude::*;

    use super::*;

    const W: WindowKey = WindowKey(match ChannelId::new(1) {
        Some(c) => c,
        None => panic!(),
    });
    const SPAM: i64 = 9;

    fn key(id: i64) -> MessageKey {
        MessageKey::Server(MessageId::new(id).unwrap())
    }

    fn msg(id: i64, author: i64) -> Arc<MessageRow> {
        Arc::new(MessageRow {
            poll: None,
            forward: None,
            key: key(id),
            channel: W.0,
            author: UserId::new(author).unwrap(),
            author_name: Arc::from("someone"),
            byline: Byline::Member,
            author_avatar: None,
            kind: None,
            content: Arc::from("text"),
            rich: rich_of("text"),
            timestamp: Arc::from("2026-12-16T18:00:00Z"),
            edited_at: None,
            attachments: Default::default(),
            link_cards: Default::default(),
            client_message_id: None,
            mentions: Default::default(),
            reply: None,
            reactions: Arc::default(),
            pinned: false,
            thread: None,
            group_event: None,
            call: None,
            sticker: None,
            state: RowState::Delivered,
        })
    }

    fn send(w: &mut MessageWindow, kind: DeltaKind) {
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind,
        });
    }

    fn append(w: &mut MessageWindow, rows: Vec<Arc<MessageRow>>) {
        send(w, DeltaKind::MessagesAppended { window: W, rows });
    }

    /// A window with messages 10, 11, ... by `authors`; [`SPAM`] is blocked.
    fn win(authors: &[i64]) -> MessageWindow {
        let mut w = MessageWindow::new(W, TimeZone::UTC);
        w.set_blocked(&[UserId::new(SPAM).unwrap()]);
        append(
            &mut w,
            (10..).zip(authors).map(|(i, a)| msg(i, *a)).collect(),
        );
        w.take_changes();
        w
    }

    fn folds(w: &MessageWindow) -> Vec<Fold> {
        (0..w.len()).map(|i| w.fold_at(i)).collect()
    }

    const HIDDEN: Fold = Fold::Hidden;
    const PLAIN: Fold = Fold::None;

    fn head(count: usize, open: bool) -> Fold {
        Fold::Head { count, open }
    }

    #[test]
    fn blocked_messages_in_a_row_fold_into_one_line() {
        let mut w = win(&[7, SPAM, SPAM, 7, SPAM]);
        let folded = [PLAIN, head(2, false), HIDDEN, PLAIN, head(1, false)];
        assert_eq!(folds(&w), folded);
        assert!(w.toggle_run(key(11)));
        assert_eq!(
            folds(&w),
            [PLAIN, head(2, true), PLAIN, PLAIN, head(1, false)]
        );
        assert_eq!(w.take_changes(), [ListChange::Changed { range: 1..3 }]);
        assert!(w.toggle_run(key(11)));
        assert_eq!(folds(&w), folded);
        assert!(!w.toggle_run(key(10)), "no run there");
    }

    #[test]
    fn a_folded_row_is_stood_for_by_its_line() {
        let mut w = win(&[7, SPAM, SPAM, SPAM, 7, SPAM, SPAM]);
        assert_eq!([0, 1, 3, 4, 6].map(|i| w.drawn_row(i)), [0, 1, 1, 4, 5]);
        assert_eq!(
            [0, 1, 4, 5].map(|i| w.next_drawn(i)),
            [Some(1), Some(4), Some(5), None]
        );
        w.toggle_run(key(11));
        assert_eq!((w.drawn_row(3), w.next_drawn(1)), (3, Some(2)));
    }

    #[test]
    fn a_shown_run_takes_new_rows_in_at_both_ends() {
        let mut w = win(&[SPAM]);
        w.toggle_run(key(10));
        append(&mut w, vec![msg(20, SPAM)]);
        send(
            &mut w,
            DeltaKind::MessagesPrepended {
                window: W,
                rows: vec![msg(1, 7), msg(2, SPAM)],
            },
        );
        assert_eq!(folds(&w), [PLAIN, head(3, true), PLAIN, PLAIN]);
    }

    #[test]
    fn the_row_after_a_removed_head_takes_its_place() {
        let mut w = win(&[7, SPAM, SPAM]);
        send(
            &mut w,
            DeltaKind::MessageRemoved {
                window: W,
                key: key(11),
            },
        );
        assert_eq!(folds(&w), [PLAIN, head(1, false)]);
        assert!(
            w.take_changes()
                .contains(&ListChange::Changed { range: 1..2 }),
            "it was drawn with no height"
        );
    }

    #[test]
    fn a_run_stops_at_the_new_line_and_at_a_record_of_the_server() {
        let mut w = win(&[SPAM, SPAM, SPAM]);
        assert!(w.set_new_line(MessageId::new(11)));
        assert_eq!(folds(&w), [head(1, false), head(2, false), HIDDEN]);
        assert!(w.set_new_line(None));
        assert_eq!(folds(&w), [head(3, false), HIDDEN, HIDDEN]);

        let mut pin = (*msg(20, SPAM)).clone();
        pin.kind = Some(MessageKind::Known(ChatMessageKind::GroupRename));
        append(&mut w, vec![Arc::new(pin), msg(21, SPAM)]);
        assert_eq!(folds(&w)[3..], [PLAIN, head(1, false)]);
    }

    #[test]
    fn a_jump_shows_the_run_it_lands_in() {
        let mut w = win(&[SPAM, SPAM, 7]);
        let jump = |message| DeltaKind::JumpTarget {
            window: W,
            message: MessageId::new(message).unwrap(),
            landing: JumpLanding::Found,
        };
        send(&mut w, jump(12));
        assert_eq!(folds(&w), [head(2, false), HIDDEN, PLAIN]);
        send(&mut w, jump(11));
        assert_eq!(folds(&w), [head(2, true), PLAIN, PLAIN]);
    }

    #[test]
    fn blocking_and_unblocking_changes_the_loaded_rows() {
        let mut w = win(&[7, SPAM, 7]);
        w.toggle_run(key(11));
        assert!(w.set_blocked(&[]));
        assert_eq!(folds(&w), [PLAIN; 3]);
        assert_eq!(
            w.take_changes().last(),
            Some(&ListChange::Changed { range: 0..3 })
        );
        assert!(w.set_blocked(&[UserId::new(SPAM).unwrap()]));
        assert_eq!(
            folds(&w)[1],
            head(1, false),
            "folded again, not still shown"
        );
        assert!(!w.set_blocked(&[UserId::new(SPAM).unwrap()]));
    }

    proptest! {
        /// Every blocked row is counted by exactly one line, whatever came
        /// and went, and a run is shown as a whole.
        #[test]
        fn lines_count_every_blocked_row_once(
            authors in proptest::collection::vec(prop_oneof![Just(7i64), Just(SPAM)], 1..20),
            steps in proptest::collection::vec((0u8..4, 0usize..24), 0..20),
        ) {
            let mut w = win(&authors);
            let mut next = 100;
            for (step, at) in steps {
                let hit = w.rows.get(at).map(|r| r.row.key);
                match (step, hit) {
                    (0, Some(k)) => { w.toggle_run(k); }
                    (1, Some(k)) => send(&mut w, DeltaKind::MessageRemoved { window: W, key: k }),
                    (2, Some(k)) => { w.set_new_line(match k { MessageKey::Server(id) => Some(id), _ => None }); }
                    _ => { append(&mut w, vec![msg(next, if at % 2 == 0 { SPAM } else { 7 })]); next += 1; }
                }
                let blocked = w.rows.iter().filter(|r| r.blocked).count();
                let mut counted = 0;
                let mut ix = 0;
                while ix < w.len() {
                    if let Fold::Head { count, open } = w.fold_at(ix) {
                        counted += count;
                        for i in ix + 1..ix + count {
                            prop_assert_eq!(w.fold_at(i), if open { PLAIN } else { HIDDEN });
                        }
                    }
                    ix += 1;
                }
                prop_assert_eq!(counted, blocked);
            }
        }
    }
}
