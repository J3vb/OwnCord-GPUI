//! `MessageWindow`: one open conversation's rows (section 4.7), with the
//! presentation data computed here and never in `render` (section 4.2):
//! the local time of each row and author grouping.
//!
//! The grouping rule is ported from J3vb/OwnCord
//! `Client/src/features/messaging/formatting.ts` (`shouldGroup`,
//! `GROUP_THRESHOLD_MS`; AGPL-3.0): the same author, and less than seven
//! minutes after the previous row.
//!
//! Every change is also recorded as a [`ListChange`] so the list view can
//! splice its `ListState` instead of re-measuring every row. A row that
//! changed in place is a [`ListChange::Changed`], never a one-row splice:
//! a splice over the list's scroll anchor would move the reader (G-220).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use owncord_client::types::{
    ClientMessageId, HistoryEdge, JumpLanding, MessageId, MessageKey, MessageRow, Rev, SessionId,
    UserId, WindowKey,
};

use crate::conversation::blocked_runs::Folds;

mod deltas;
mod grouping;

pub(crate) use grouping::parse_ms;
use grouping::{groups_with, new_day};

/// Rows closer than this (and by the same author) form one group.
pub const GROUP_THRESHOLD_MS: i64 = 7 * 60 * 1000;

/// How a list view must update after changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListChange {
    /// Rows `range` (old indices) were replaced by `count` rows.
    Splice {
        /// Old rows replaced.
        range: Range<usize>,
        /// New rows in their place.
        count: usize,
    },
    /// Rows `range` (current indices) changed in place: same rows, new
    /// content or grouping, maybe a new height.
    Changed {
        /// Rows changed.
        range: Range<usize>,
    },
    /// Everything was replaced; the window holds `count` rows.
    Reset {
        /// Rows now.
        count: usize,
    },
}

/// A jump to a message, answered: the list scrolls to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JumpTo {
    /// The message.
    pub message: MessageId,
    /// How it ended.
    pub landing: JumpLanding,
}

/// A row and its presentation data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRow {
    /// The row.
    pub row: Arc<MessageRow>,
    /// When it was sent, in local time (`None`: no or unreadable time).
    pub local_time: Option<DateTime>,
    /// The row starts an author group (shows name, avatar and time).
    pub starts_group: bool,
    /// The row is the first of its local day in the window: a day divider
    /// goes above it (it then also starts a group).
    pub starts_day: bool,
    /// The author is blocked, so the row folds away with its neighbours.
    pub(crate) blocked: bool,
    /// The row is the first of its run of folded rows.
    pub(crate) starts_run: bool,
    pub(crate) ms: Option<i64>,
}

/// One open conversation.
#[derive(Debug)]
pub struct MessageWindow {
    key: WindowKey,
    session: Option<SessionId>,
    tz: TimeZone,
    pub(crate) rows: Vec<WindowRow>,
    stale: bool,
    older: HistoryEdge,
    newer: HistoryEdge,
    rev: Rev,
    pub(crate) changes: Vec<ListChange>,
    /// An answered jump the list has not scrolled to yet.
    jump: Option<JumpTo>,
    /// The message a jump landed on, marked until the view clears it.
    highlight: Option<MessageId>,
    /// Messages deleted while the window was open (a row can also leave
    /// because history was released, which is no deletion).
    deleted: HashSet<MessageId>,
    /// Whose messages fold away.
    pub(crate) folds: Folds,
}

impl MessageWindow {
    /// An empty window for `key`; times are shown in `tz`.
    pub fn new(key: WindowKey, tz: TimeZone) -> Self {
        Self {
            key,
            session: None,
            tz,
            rows: Vec::new(),
            stale: false,
            older: HistoryEdge::Loading,
            newer: HistoryEdge::End,
            rev: Rev::default(),
            changes: Vec::new(),
            jump: None,
            highlight: None,
            deleted: HashSet::new(),
            folds: Folds::default(),
        }
    }

    /// The session whose rows the window holds.
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The window's key.
    pub fn key(&self) -> WindowKey {
        self.key
    }

    /// The loaded row of server message `id`, if any.
    pub fn row_by_id(&self, id: owncord_client::types::MessageId) -> Option<&WindowRow> {
        self.rows
            .iter()
            .rev()
            .find(|r| r.row.server_id() == Some(id))
    }

    /// The rows, oldest first.
    pub fn rows(&self) -> &[WindowRow] {
        &self.rows
    }

    /// Number of rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The authors of the loaded user messages, newest first, each once:
    /// the mention list puts them first.
    pub fn recent_authors(&self) -> Vec<UserId> {
        let mut out: Vec<UserId> = Vec::new();
        for r in self.rows.iter().rev() {
            if !r.row.is_server_row() && !out.contains(&r.row.author) {
                out.push(r.row.author);
            }
        }
        out
    }

    /// Whether the window holds no row.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The window has no live subscription (section 4.8).
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Older history: whether more can be loaded above the first row.
    /// `Loading` until the reducer's first `HistoryChanged` for the window,
    /// which comes in the group of its first snapshot.
    pub fn older(&self) -> HistoryEdge {
        self.older
    }

    /// Newer history: anything but `End` means the window does not reach
    /// the live tail (the reader is deep in history).
    pub fn newer(&self) -> HistoryEdge {
        self.newer
    }

    /// The last revision applied.
    pub fn rev(&self) -> Rev {
        self.rev
    }

    /// Takes the jump answered since the last call.
    pub fn take_jump(&mut self) -> Option<JumpTo> {
        self.jump.take()
    }

    /// Whether `message` was deleted while the window was open.
    pub fn was_deleted(&self, message: MessageId) -> bool {
        self.deleted.contains(&message)
    }

    /// The message a jump landed on, while it is marked.
    pub fn highlight(&self) -> Option<MessageId> {
        self.highlight
    }

    /// Stops marking `message` (its mark timed out). Returns whether it was
    /// the one marked.
    pub fn clear_highlight(&mut self, message: MessageId) -> bool {
        let was = self.highlight == Some(message);
        if was {
            self.highlight = None;
        }
        was
    }

    /// Every row may draw differently (a server setting they follow
    /// changed): the list measures them all again, keeping its place.
    pub fn redraw_all(&mut self) {
        if !self.rows.is_empty() {
            self.changes.push(ListChange::Changed {
                range: 0..self.rows.len(),
            });
        }
    }

    /// Takes the list changes recorded since the last call.
    pub fn take_changes(&mut self) -> Vec<ListChange> {
        std::mem::take(&mut self.changes)
    }

    fn entry(&self, row: Arc<MessageRow>) -> WindowRow {
        let ms = parse_ms(&row.timestamp);
        let local_time = ms
            .and_then(|m| Timestamp::from_millisecond(m).ok())
            .map(|t| self.tz.to_datetime(t));
        WindowRow {
            blocked: self.folds.takes(&row),
            row,
            local_time,
            starts_group: true,
            starts_day: true,
            starts_run: false,
            ms,
        }
    }

    fn position(&self, key: &MessageKey) -> Option<usize> {
        self.rows.iter().rposition(|r| r.row.key == *key)
    }

    /// Recomputes `starts_group` and `starts_day` for row `i`; records a
    /// one-row change when either flipped on a row that was not already part
    /// of a recorded change.
    fn regroup(&mut self, i: usize, record: bool) {
        let (day, starts) = match (
            i.checked_sub(1).and_then(|p| self.rows.get(p)),
            self.rows.get(i),
        ) {
            (Some(prev), Some(row)) => {
                let day = new_day(prev, row);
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

    /// Recomputes the presentation data of every row, all in place.
    pub(crate) fn regroup_all(&mut self) {
        for i in 0..self.rows.len() {
            self.regroup(i, false);
        }
        self.settle_folds();
        self.redraw_all();
    }

    /// Drops unloaded rows: one ranged splice per contiguous run, so a trim
    /// of 1,500 rows is one list change, not 1,500.
    fn unload(&mut self, keys: &[MessageKey]) -> bool {
        if keys.is_empty() {
            return false;
        }
        let gone: std::collections::HashSet<&MessageKey> = keys.iter().collect();
        let mut i = 0;
        let mut changed = false;
        while i < self.rows.len() {
            if !self.rows.get(i).is_some_and(|r| gone.contains(&r.row.key)) {
                i += 1;
                continue;
            }
            let mut end = i;
            while self
                .rows
                .get(end)
                .is_some_and(|r| gone.contains(&r.row.key))
            {
                end += 1;
            }
            self.rows.drain(i..end);
            self.changes.push(ListChange::Splice {
                range: i..end,
                count: 0,
            });
            self.regroup(i, true);
            changed = true;
        }
        changed
    }

    fn reset(&mut self, rows: &[Arc<MessageRow>]) {
        self.rows = rows.iter().map(|r| self.entry(Arc::clone(r))).collect();
        for i in 0..self.rows.len() {
            self.regroup(i, false);
        }
        self.changes.clear();
        self.changes.push(ListChange::Reset {
            count: self.rows.len(),
        });
    }

    fn replace_at(&mut self, i: usize, row: Arc<MessageRow>) {
        let entry = self.entry(row);
        if let Some(slot) = self.rows.get_mut(i) {
            *slot = entry;
        }
        self.regroup(i, false);
        self.changes.push(ListChange::Changed { range: i..i + 1 });
        self.regroup(i + 1, true);
    }

    fn remove_at(&mut self, i: usize) {
        self.rows.remove(i);
        self.changes.push(ListChange::Splice {
            range: i..i + 1,
            count: 0,
        });
        self.regroup(i, true);
    }

    /// An echo became `row`. A message history already brought in is not
    /// shown twice, and one confirmed after later messages (a retry) moves
    /// below them, where the server has it.
    fn reconcile(&mut self, local: ClientMessageId, row: &Arc<MessageRow>) -> bool {
        let echo = self.position(&MessageKey::Local(local));
        let shown = self.position(&row.key);
        let Some(echo) = echo else {
            if let Some(i) = shown {
                self.replace_at(i, Arc::clone(row));
            }
            return shown.is_some();
        };
        if shown.is_some() {
            self.remove_at(echo);
            if let Some(i) = self.position(&row.key) {
                self.replace_at(i, Arc::clone(row));
            }
            return true;
        }
        let id = row.server_id();
        let last_older = self
            .rows
            .iter()
            .rposition(|r| r.row.server_id().is_some_and(|x| Some(x) < id));
        match last_older {
            Some(after) if after > echo => {
                self.remove_at(echo);
                let entry = self.entry(Arc::clone(row));
                self.rows.insert(after, entry);
                self.changes.push(ListChange::Splice {
                    range: after..after,
                    count: 1,
                });
                self.regroup(after, false);
                self.regroup(after + 1, true);
            }
            _ => self.replace_at(echo, Arc::clone(row)),
        }
        true
    }
}

/// Index of rows by key, for tests and callers that look rows up.
pub fn index_by_key(rows: &[WindowRow]) -> HashMap<MessageKey, usize> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| (r.row.key, i))
        .collect()
}

#[cfg(test)]
mod tests;
