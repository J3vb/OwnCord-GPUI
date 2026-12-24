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

use crate::conversation::window::{ListChange, MessageWindow};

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
mod tests;
