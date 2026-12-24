//! The record of what a list view has to do to follow the rows.

use super::{ListChange, MessageWindow};

/// Most changes kept for a list. One on screen takes them with each draw; a
/// window that no list shows (the app in its tray) would record without end.
const MOST: usize = 1000;

impl MessageWindow {
    /// Takes the list changes recorded since the last call.
    pub fn take_changes(&mut self) -> Vec<ListChange> {
        std::mem::take(&mut self.changes)
    }

    /// Puts one reset in the place of a record nobody took for long.
    pub(super) fn limit_changes(&mut self) {
        if self.changes.len() > MOST {
            let count = self.rows.len();
            self.changes = vec![ListChange::Reset { count }];
        }
    }
}
