//! Which rows of a window stand under one author and one day, and which start
//! a run.
//!
//! The grouping rule is ported from J3vb/OwnCord
//! `Client/src/features/messaging/formatting.ts` (`shouldGroup`,
//! `GROUP_THRESHOLD_MS`; AGPL-3.0): the same author, and less than seven
//! minutes after the previous row.

use owncord_client::types::Byline;

use super::{GROUP_THRESHOLD_MS, ListChange, MessageWindow, WindowRow};

/// `row` falls on another local day than `prev` (both times known). A
/// message not sent yet stands below later ones: an earlier day is none.
fn new_day(prev: &WindowRow, row: &WindowRow) -> bool {
    match (prev.local_time, row.local_time) {
        (Some(a), Some(b)) if unsent(row) => a.date() < b.date(),
        (Some(a), Some(b)) => a.date() != b.date(),
        _ => false,
    }
}

fn unsent(row: &WindowRow) -> bool {
    row.row.server_id().is_none()
}

fn groups_with(prev: &WindowRow, row: &WindowRow) -> bool {
    // A reply carries its quote above the head, so it starts a group.
    if row.row.reply.is_some() {
        return false;
    }
    // A row the server wrote from a kind (a group DM event, a pin) is a
    // line of its own: it never joins a group, and the next message does
    // not join it.
    if row.row.kind.is_some() || prev.row.kind.is_some() {
        return false;
    }
    match (prev.ms, row.ms) {
        (Some(a), Some(b)) => {
            // Webhook posts and imported messages of different names can
            // share an account.
            prev.row.author == row.row.author
                && prev.row.byline == row.row.byline
                && (row.row.byline == Byline::Member || prev.row.author_name == row.row.author_name)
                && b.saturating_sub(a) < GROUP_THRESHOLD_MS
        }
        _ => false,
    }
}

impl MessageWindow {
    /// Recomputes `starts_group` and `starts_day` for row `i`; records a
    /// one-row change when either flipped on a row that was not already part
    /// of a recorded change.
    pub(super) fn regroup(&mut self, i: usize, record: bool) {
        let (day, starts) = match (
            i.checked_sub(1).and_then(|p| self.rows.get(p)),
            self.rows.get(i),
        ) {
            (Some(prev), Some(row)) => {
                let day = new_day(self.day_above(i).unwrap_or(prev), row);
                (day, day || !groups_with(prev, row))
            }
            (None, Some(row)) => (row.local_time.is_some(), true),
            _ => return,
        };
        let run = self.opens_run(i, day);
        if let Some(r) = self.rows.get_mut(i)
            && (r.starts_group != starts || r.starts_day != day || r.starts_run != run)
        {
            r.starts_group = starts;
            r.starts_day = day;
            r.starts_run = run;
            if record {
                self.changes.push(ListChange::Changed { range: i..i + 1 });
            }
        }
    }

    /// The row whose day row `i` stands under: the one above it, unless that
    /// is an unsent message of an earlier day than its neighbours.
    fn day_above(&self, i: usize) -> Option<&WindowRow> {
        let above = self.rows.get(..i)?;
        above
            .iter()
            .rfind(|r| r.starts_day || !unsent(r))
            .or_else(|| above.first())
    }

    /// Regroups row `i`, which has a new neighbour above it, and what an
    /// unsent row there passes on.
    pub(super) fn regroup_below(&mut self, mut i: usize) {
        self.regroup(i, true);
        while self.rows.get(i).is_some_and(unsent) {
            i += 1;
            self.regroup(i, true);
        }
    }
}
