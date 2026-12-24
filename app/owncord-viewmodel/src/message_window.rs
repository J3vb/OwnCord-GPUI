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

mod grouping;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use owncord_client::types::{
    ClientMessageId, Delta, DeltaKind, HistoryEdge, JumpLanding, MessageId, MessageKey, MessageRow,
    Rev, SessionId, UserId, WindowKey,
};

use crate::blocked_runs::Folds;

mod changes;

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

pub(crate) fn parse_ms(ts: &str) -> Option<i64> {
    ts.parse::<Timestamp>().ok().map(Timestamp::as_millisecond)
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

    fn entry(&self, row: Arc<MessageRow>) -> WindowRow {
        let ms = parse_ms(&row.timestamp);
        WindowRow {
            blocked: self.folds.takes(&row),
            row,
            local_time: local(ms, &self.tz),
            starts_group: true,
            starts_day: true,
            starts_run: false,
            ms,
        }
    }

    fn position(&self, key: &MessageKey) -> Option<usize> {
        self.rows.iter().rposition(|r| r.row.key == *key)
    }

    /// Places every row on its day in `tz`.
    pub(crate) fn set_tz(&mut self, tz: &TimeZone) {
        self.tz = tz.clone();
        for row in &mut self.rows {
            row.local_time = local(row.ms, tz);
        }
        self.regroup_all();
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
            self.regroup_below(i);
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
        self.regroup_below(i + 1);
    }

    /// Also notes one that is not loaded: a thread's first message, a reply
    /// being written and the Media window ask for it.
    fn removed(&mut self, key: &MessageKey) -> bool {
        let noted = matches!(key, MessageKey::Server(id) if self.deleted.insert(*id));
        let shown = self.position(key);
        if let Some(i) = shown {
            self.remove_at(i);
        }
        noted || shown.is_some()
    }

    fn remove_at(&mut self, i: usize) {
        self.rows.remove(i);
        self.changes.push(ListChange::Splice {
            range: i..i + 1,
            count: 0,
        });
        self.regroup_below(i);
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
                self.regroup_below(after + 1);
            }
            _ => self.replace_at(echo, Arc::clone(row)),
        }
        true
    }

    /// Applies one delta. Returns whether the window changed. Deltas for
    /// other windows are ignored; a delta of a new session starts over.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let changed = self.apply_kind(delta);
        if changed {
            self.settle_folds();
            self.limit_changes();
        }
        changed
    }

    fn apply_kind(&mut self, delta: &Delta) -> bool {
        if matches!(delta.kind, DeltaKind::SessionEnded) {
            if self.session != Some(delta.session_id) {
                return false;
            }
            self.session = None;
            self.folds = Folds::default();
            self.stale = false;
            self.jump = None;
            self.highlight = None;
            self.older = HistoryEdge::Loading;
            self.newer = HistoryEdge::End;
            self.reset(&[]);
            return true;
        }
        if delta.kind.window() != Some(self.key) {
            return false;
        }
        if self.session != Some(delta.session_id) {
            self.session = Some(delta.session_id);
            self.folds.shown.clear();
            self.jump = None;
            self.highlight = None;
            self.older = HistoryEdge::Loading;
            self.newer = HistoryEdge::End;
            if !self.rows.is_empty() {
                self.reset(&[]);
            }
        }
        self.rev = self.rev.max(delta.rev);
        match &delta.kind {
            DeltaKind::MessagesAppended { rows, .. } => {
                // A row the window already shows is not shown twice.
                let fresh: Vec<&Arc<MessageRow>> = rows
                    .iter()
                    .filter(|r| self.position(&r.key).is_none())
                    .collect();
                if fresh.is_empty() {
                    return false;
                }
                let at = self.rows.len();
                for r in &fresh {
                    let e = self.entry(Arc::clone(r));
                    self.rows.push(e);
                }
                for i in at..self.rows.len() {
                    self.regroup(i, false);
                }
                self.changes.push(ListChange::Splice {
                    range: at..at,
                    count: fresh.len(),
                });
                true
            }
            DeltaKind::MessagesPrepended { rows, .. } => {
                // Contract (delta.rs): every row is new to the window and
                // older than its first row, so nothing is filtered here; a
                // filter would hide a replace or remove the accumulator
                // merged into this delta.
                debug_assert!(rows.iter().all(|r| self.position(&r.key).is_none()));
                let fresh: Vec<WindowRow> =
                    rows.iter().map(|r| self.entry(Arc::clone(r))).collect();
                if fresh.is_empty() {
                    return false;
                }
                let n = fresh.len();
                self.rows.splice(0..0, fresh);
                for i in 0..n {
                    self.regroup(i, false);
                }
                self.changes.push(ListChange::Splice {
                    range: 0..0,
                    count: n,
                });
                // The old first row may now join the last prepended group.
                self.regroup_below(n);
                true
            }
            DeltaKind::MessagesUnloaded { keys, .. } => self.unload(keys),
            DeltaKind::HistoryChanged { older, newer, .. } => {
                let changed = (self.older, self.newer) != (*older, *newer);
                self.older = *older;
                self.newer = *newer;
                changed
            }
            DeltaKind::MessageReplaced { row, .. } => match self.position(&row.key) {
                Some(i) => {
                    self.replace_at(i, Arc::clone(row));
                    true
                }
                None => false,
            },
            DeltaKind::EchoReconciled { local, row, .. } => self.reconcile(*local, row),
            DeltaKind::MessageRemoved { key, .. } => self.removed(key),
            DeltaKind::WindowSnapshot { rows, stale, .. } => {
                self.reset(rows);
                self.stale = *stale;
                true
            }
            DeltaKind::WindowFreshness { stale, .. } => {
                let changed = self.stale != *stale;
                self.stale = *stale;
                changed
            }
            DeltaKind::JumpTarget {
                message, landing, ..
            } => {
                self.jump = Some(JumpTo {
                    message: *message,
                    landing: *landing,
                });
                self.highlight = (*landing == JumpLanding::Found).then_some(*message);
                if let Some(message) = self.highlight {
                    self.unfold(message);
                }
                true
            }
            _ => false,
        }
    }
}

/// Index of rows by key, for tests and callers that look rows up.
pub fn index_by_key(rows: &[WindowRow]) -> HashMap<MessageKey, usize> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| (r.row.key, i))
        .collect()
}

/// `ms` as the clocks in `tz` show it.
fn local(ms: Option<i64>, tz: &TimeZone) -> Option<DateTime> {
    let at = Timestamp::from_millisecond(ms?).ok()?;
    Some(tz.to_datetime(at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{Byline, ChannelId, MessageId, RowState, UserId, rich_of};
    use proptest::prelude::*;

    const W: WindowKey = WindowKey(match ChannelId::new(1) {
        Some(c) => c,
        None => panic!(),
    });

    fn sid(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn msg(id: i64, author: i64, minute: u32) -> Arc<MessageRow> {
        Arc::new(MessageRow {
            key: MessageKey::Server(MessageId::new(id).unwrap()),
            channel: W.0,
            author: UserId::new(author).unwrap(),
            author_name: Arc::from(format!("user{author}")),
            byline: Byline::Member,
            author_avatar: None,
            kind: None,
            content: Arc::from(format!("m{id}")),
            rich: rich_of(&format!("m{id}")),
            timestamp: Arc::from(format!("2026-12-16T18:{minute:02}:00Z")),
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
            poll: None,
            forward: None,
            state: RowState::Delivered,
        })
    }

    fn d(kind: DeltaKind) -> Delta {
        Delta {
            session_id: sid(1),
            rev: Rev(1),
            kind,
        }
    }

    fn win() -> MessageWindow {
        MessageWindow::new(W, TimeZone::UTC)
    }

    /// Replays recorded changes onto a list of keys the way `ListState`
    /// splices item counts, and checks it matches the window.
    fn replay(model: &mut Vec<Option<MessageKey>>, w: &mut MessageWindow) {
        for c in w.take_changes() {
            match c {
                ListChange::Reset { count } => *model = vec![None; count],
                ListChange::Splice { range, count } => {
                    model.splice(range, std::iter::repeat_n(None, count));
                }
                ListChange::Changed { range } => assert!(range.end <= model.len()),
            }
        }
        assert_eq!(model.len(), w.len());
    }

    /// A window goes on without a list while the app is in its tray: the
    /// record of changes stays small, and the next list can still follow it.
    #[test]
    fn a_window_no_list_shows_keeps_no_endless_record() {
        let mut w = win();
        let mut model = Vec::new();
        for id in 1..=20_000 {
            let rows = vec![msg(id, id % 3 + 1, 0)];
            w.apply(&d(DeltaKind::MessagesAppended { window: W, rows }));
            if w.len() > 50 {
                let keys = w.rows()[..1].iter().map(|r| r.row.key).collect();
                w.apply(&d(DeltaKind::MessagesUnloaded { window: W, keys }));
            }
        }
        assert!(w.changes.len() <= 1000, "{}", w.changes.len());
        replay(&mut model, &mut w);
        assert_eq!(model.len(), 50);
    }

    #[test]
    fn appends_group_by_author_and_time() {
        let mut w = win();
        assert!(w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), msg(2, 7, 3), msg(3, 8, 4), msg(4, 8, 20)],
        })));
        let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
        assert_eq!(starts, [true, false, true, true]);
        let t = w.rows()[0].local_time.unwrap();
        assert_eq!((t.hour(), t.minute()), (18, 0));
        assert_eq!(
            w.take_changes(),
            vec![ListChange::Splice {
                range: 0..0,
                count: 4
            }]
        );
    }

    #[test]
    fn a_row_written_from_a_kind_is_a_line_of_its_own() {
        use owncord_client::types::{ChatMessageKind, MessageKind};
        let mut w = win();
        let mut event = (*msg(2, 7, 1)).clone();
        event.kind = Some(MessageKind::Known(ChatMessageKind::GroupRename));
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), Arc::new(event), msg(3, 7, 2)],
        }));
        let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
        assert_eq!(
            starts,
            [true, true, true],
            "same author, a minute apart, and still three groups"
        );
    }

    fn at(id: i64, author: i64, ts: &str) -> Arc<MessageRow> {
        let mut r = (*msg(id, author, 0)).clone();
        r.timestamp = Arc::from(ts);
        Arc::new(r)
    }

    #[test]
    fn another_time_zone_moves_the_days() {
        let mut w = MessageWindow::new(W, TimeZone::fixed(jiff::tz::offset(1)));
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![
                at(12, 7, "2026-12-16T22:58:00Z"),
                at(13, 7, "2026-12-16T23:01:00Z"),
            ],
        }));
        let days = |w: &MessageWindow| -> Vec<_> {
            let day = |r: &WindowRow| (r.starts_day, r.local_time.unwrap().day());
            w.rows().iter().map(day).collect()
        };
        assert_eq!(days(&w), [(true, 16), (true, 17)]);
        w.take_changes();
        w.set_tz(&TimeZone::UTC);
        assert_eq!(days(&w), [(true, 16), (false, 16)]);
        assert_eq!(w.take_changes(), [ListChange::Changed { range: 0..2 }]);
    }

    #[test]
    fn a_new_local_day_gets_a_divider_and_a_new_group() {
        let tz = TimeZone::fixed(jiff::tz::offset(1));
        let mut w = MessageWindow::new(W, tz);
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![
                at(11, 7, "2026-12-16T22:55:00Z"),
                at(12, 7, "2026-12-16T22:58:00Z"),
                at(13, 7, "2026-12-16T23:01:00Z"),
            ],
        }));
        let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
        let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
        assert_eq!(day, [true, false, true], "00:01 local is the next day");
        assert_eq!(starts, [true, false, true], "the divider breaks the group");
        w.take_changes();
        w.apply(&d(DeltaKind::MessagesPrepended {
            window: W,
            rows: vec![at(10, 7, "2026-12-16T22:52:00Z")],
        }));
        let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
        assert_eq!(day, [true, false, false, true]);
        assert_eq!(
            w.take_changes(),
            vec![
                ListChange::Splice {
                    range: 0..0,
                    count: 1
                },
                ListChange::Changed { range: 1..2 },
            ],
            "the old first row loses its divider in place"
        );
    }

    /// A message that failed yesterday stands under today's. Edge case:
    /// today's rows above it go, and it heads the list.
    #[test]
    fn an_unsent_message_of_an_earlier_day_gets_no_divider() {
        let mut w = win();
        let days =
            |w: &MessageWindow| -> Vec<bool> { w.rows().iter().map(|r| r.starts_day).collect() };
        let (_, failed) = echo(9, 0);
        let mut failed = (*failed).clone();
        failed.timestamp = Arc::from("2026-12-15T10:00:00Z");
        w.apply(&d(DeltaKind::WindowSnapshot {
            window: W,
            rev: Rev(1),
            rows: Arc::from(vec![at(1, 7, "2026-12-16T10:00:00Z"), Arc::new(failed)]),
            stale: false,
        }));
        let mut model = Vec::new();
        replay(&mut model, &mut w);
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![at(2, 7, "2026-12-16T11:00:00Z")],
        }));
        assert_eq!(days(&w), [true, false, false]);
        w.apply(&d(DeltaKind::MessageRemoved {
            window: W,
            key: MessageKey::Server(MessageId::new(1).unwrap()),
        }));
        assert_eq!(days(&w), [true, true]);
        replay(&mut model, &mut w);
    }

    /// Edge case: the message is not among the loaded rows.
    #[test]
    fn a_deleted_message_is_known_as_deleted_without_its_row() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(5, 7, 0)],
        }));
        w.take_changes();
        let old = MessageId::new(1).unwrap();
        let gone = d(DeltaKind::MessageRemoved {
            window: W,
            key: MessageKey::Server(old),
        });
        assert!(w.apply(&gone), "a view that shows it hears of it");
        assert!(w.was_deleted(old) && w.take_changes().is_empty());
        assert!(!w.apply(&gone));
    }

    #[test]
    fn a_row_without_a_time_gets_no_divider() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![at(1, 7, "garbage"), at(2, 7, "2026-12-16T10:00:00Z")],
        }));
        let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
        assert_eq!(day, [false, false]);
    }

    #[test]
    fn an_append_of_a_shown_row_does_not_show_it_twice() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), msg(2, 7, 1)],
        }));
        w.take_changes();
        assert!(w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(2, 7, 1), msg(3, 7, 2)],
        })));
        assert_eq!(w.len(), 3);
        assert_eq!(
            w.take_changes(),
            vec![ListChange::Splice {
                range: 2..2,
                count: 1
            }]
        );
        assert!(!w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(3, 7, 2)],
        })));
    }

    #[test]
    fn prepend_goes_above_and_regroups_the_old_first_row_in_place() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(10, 7, 5), msg(11, 8, 6)],
        }));
        w.take_changes();
        assert!(w.apply(&d(DeltaKind::MessagesPrepended {
            window: W,
            rows: vec![msg(3, 8, 1), msg(4, 7, 4)],
        })));
        let keys: Vec<_> = w.rows().iter().map(|r| r.row.key).collect();
        assert_eq!(
            keys,
            [3, 4, 10, 11].map(|i| MessageKey::Server(MessageId::new(i).unwrap()))
        );
        let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
        assert_eq!(starts, [true, true, false, true]);
        assert_eq!(
            w.take_changes(),
            vec![
                ListChange::Splice {
                    range: 0..0,
                    count: 2
                },
                ListChange::Changed { range: 2..3 },
            ]
        );
    }

    #[test]
    fn unloading_a_run_is_one_splice_and_regroups_the_new_edge() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), msg(2, 8, 1), msg(3, 8, 2), msg(4, 8, 3)],
        }));
        w.take_changes();
        let key = |i| MessageKey::Server(MessageId::new(i).unwrap());
        assert!(w.apply(&d(DeltaKind::MessagesUnloaded {
            window: W,
            keys: vec![key(1), key(2)],
        })));
        assert_eq!(w.len(), 2);
        assert!(
            w.rows()[0].starts_group,
            "the new first row heads its group"
        );
        assert_eq!(
            w.take_changes(),
            vec![
                ListChange::Splice {
                    range: 0..2,
                    count: 0
                },
                ListChange::Changed { range: 0..1 },
            ]
        );
    }

    #[test]
    fn history_edges_follow_the_deltas_and_reset_with_the_session() {
        let mut w = win();
        assert_eq!(
            (w.older(), w.newer()),
            (HistoryEdge::Loading, HistoryEdge::End)
        );
        assert!(w.apply(&d(DeltaKind::HistoryChanged {
            window: W,
            older: HistoryEdge::End,
            newer: HistoryEdge::More,
        })));
        assert!(!w.apply(&d(DeltaKind::HistoryChanged {
            window: W,
            older: HistoryEdge::End,
            newer: HistoryEdge::More,
        })));
        assert_eq!(
            (w.older(), w.newer()),
            (HistoryEdge::End, HistoryEdge::More)
        );
        let ended = Delta {
            session_id: sid(1),
            rev: Rev(2),
            kind: DeltaKind::SessionEnded,
        };
        assert!(w.apply(&ended));
        assert_eq!(
            (w.older(), w.newer()),
            (HistoryEdge::Loading, HistoryEdge::End)
        );
    }

    #[test]
    fn a_reply_starts_its_own_group() {
        let mut w = win();
        let mut reply = (*msg(2, 7, 1)).clone();
        reply.reply = Some(Arc::new(owncord_client::types::ReplyRef {
            id: MessageId::new(1).unwrap(),
            snippet: None,
        }));
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), Arc::new(reply), msg(3, 7, 2)],
        }));
        let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
        assert_eq!(starts, [true, true, false]);
    }

    #[test]
    fn removal_regroups_the_next_row() {
        let mut w = win();
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), msg(2, 8, 1), msg(3, 7, 2)],
        }));
        w.take_changes();
        w.apply(&d(DeltaKind::MessageRemoved {
            window: W,
            key: MessageKey::Server(MessageId::new(2).unwrap()),
        }));
        assert!(!w.rows()[1].starts_group, "now follows its own author");
        assert_eq!(
            w.take_changes(),
            vec![
                ListChange::Splice {
                    range: 1..2,
                    count: 0
                },
                ListChange::Changed { range: 1..2 },
            ]
        );
    }

    #[test]
    fn echo_reconciles_in_place_and_snapshot_resets() {
        let mut w = win();
        let local =
            ClientMessageId::parse("1800000000000:6f1c2b9e-3d4a-4b5c-8d6e-7f8091a2b3c4").unwrap();
        let mut echo = (*msg(9, 7, 1)).clone();
        echo.key = MessageKey::Local(local);
        echo.state = RowState::Pending;
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), Arc::new(echo)],
        }));
        assert!(w.apply(&d(DeltaKind::EchoReconciled {
            window: W,
            local,
            row: msg(9, 7, 1),
        })));
        assert_eq!(w.len(), 2);
        assert_eq!(w.rows()[1].row.state, RowState::Delivered);
        assert!(w.apply(&d(DeltaKind::WindowSnapshot {
            window: W,
            rev: Rev(5),
            rows: Arc::from(vec![msg(3, 7, 0)]),
            stale: true,
        })));
        assert!(w.is_stale());
        assert_eq!(w.len(), 1);
        assert_eq!(w.take_changes(), vec![ListChange::Reset { count: 1 }]);
        assert!(w.apply(&d(DeltaKind::WindowFreshness {
            window: W,
            stale: false
        })));
        assert!(!w.apply(&d(DeltaKind::WindowFreshness {
            window: W,
            stale: false
        })));
    }

    fn echo(id: i64, minute: u32) -> (ClientMessageId, Arc<MessageRow>) {
        let local =
            ClientMessageId::parse("1800000000000:6f1c2b9e-3d4a-4b5c-8d6e-7f8091a2b3c4").unwrap();
        let mut echo = (*msg(id, 7, minute)).clone();
        echo.key = MessageKey::Local(local);
        echo.state = RowState::Pending;
        (local, Arc::new(echo))
    }

    fn ids(w: &MessageWindow) -> Vec<Option<i64>> {
        w.rows()
            .iter()
            .map(|r| r.row.server_id().map(MessageId::get))
            .collect()
    }

    #[test]
    fn a_confirmed_message_history_already_holds_is_shown_once() {
        let mut w = win();
        let (local, sending) = echo(2, 1);
        w.apply(&d(DeltaKind::WindowSnapshot {
            window: W,
            rev: Rev(1),
            rows: Arc::from(vec![msg(1, 7, 0), msg(2, 7, 1), sending]),
            stale: false,
        }));
        let mut model = Vec::new();
        replay(&mut model, &mut w);
        assert!(w.apply(&d(DeltaKind::EchoReconciled {
            window: W,
            local,
            row: msg(2, 7, 1),
        })));
        assert_eq!(ids(&w), [Some(1), Some(2)]);
        replay(&mut model, &mut w);
    }

    #[test]
    fn a_retried_message_moves_below_the_ones_stored_before_it() {
        let mut w = win();
        let (local, failed) = echo(5, 1);
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0), failed, msg(3, 8, 2), msg(4, 8, 3)],
        }));
        let mut model = Vec::new();
        replay(&mut model, &mut w);
        assert!(w.apply(&d(DeltaKind::EchoReconciled {
            window: W,
            local,
            row: msg(5, 7, 4),
        })));
        assert_eq!(ids(&w), [Some(1), Some(3), Some(4), Some(5)]);
        replay(&mut model, &mut w);
    }

    #[test]
    fn other_windows_and_sessions_are_kept_apart() {
        let mut w = win();
        let other = WindowKey(ChannelId::new(2).unwrap());
        assert!(!w.apply(&d(DeltaKind::MessagesAppended {
            window: other,
            rows: vec![msg(1, 7, 0)]
        })));
        w.apply(&d(DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(1, 7, 0)],
        }));
        // A new session's first delta starts the window over.
        let next = Delta {
            session_id: sid(2),
            rev: Rev(1),
            kind: DeltaKind::MessagesAppended {
                window: W,
                rows: vec![msg(5, 7, 0)],
            },
        };
        assert!(w.apply(&next));
        assert_eq!(w.len(), 1);
        // The old session's barrier does not clear the new session's rows.
        let ended = Delta {
            session_id: sid(1),
            rev: Rev(9),
            kind: DeltaKind::SessionEnded,
        };
        assert!(!w.apply(&ended));
        assert_eq!(w.len(), 1);
    }

    #[derive(Debug, Clone)]
    enum Op {
        Append(Vec<(i64, u32)>),
        Prepend(Vec<(i64, u32)>),
        Replace(usize),
        Remove(usize),
        Unload(bool, usize),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            prop::collection::vec((1i64..4, 0u32..59), 1..4).prop_map(Op::Append),
            prop::collection::vec((1i64..4, 0u32..59), 1..4).prop_map(Op::Prepend),
            (0usize..20).prop_map(Op::Replace),
            (0usize..20).prop_map(Op::Remove),
            (any::<bool>(), 0usize..6).prop_map(|(front, n)| Op::Unload(front, n)),
        ]
    }

    proptest! {
        /// Replaying the recorded list changes always yields the window's
        /// row count, and grouping always equals a fresh computation.
        #[test]
        fn list_changes_track_the_rows(ops in prop::collection::vec(op(), 1..30)) {
            let mut w = win();
            let mut model = Vec::new();
            let mut next = 1_000i64;
            let mut first = 1_000i64;
            for o in ops {
                match o {
                    Op::Append(rows) => {
                        let rows = rows.into_iter().map(|(a, m)| { next += 1; msg(next, a, m) }).collect();
                        w.apply(&d(DeltaKind::MessagesAppended { window: W, rows }));
                    }
                    Op::Prepend(rows) => {
                        let mut rows: Vec<_> = rows.into_iter().map(|(a, m)| { first -= 1; msg(first, a, m) }).collect();
                        rows.reverse();
                        w.apply(&d(DeltaKind::MessagesPrepended { window: W, rows }));
                    }
                    Op::Replace(i) => if let Some(r) = w.rows().get(i).map(|r| r.row.clone()) {
                        let mut n = (*r).clone();
                        n.set_content("edited");
                        w.apply(&d(DeltaKind::MessageReplaced { window: W, row: Arc::new(n) }));
                    },
                    Op::Remove(i) => if let Some(k) = w.rows().get(i).map(|r| r.row.key) {
                        w.apply(&d(DeltaKind::MessageRemoved { window: W, key: k }));
                    },
                    Op::Unload(front, n) => {
                        let len = w.len();
                        let n = n.min(len);
                        let range = if front { 0..n } else { len - n..len };
                        let keys = w.rows()[range].iter().map(|r| r.row.key).collect();
                        w.apply(&d(DeltaKind::MessagesUnloaded { window: W, keys }));
                    }
                }
                replay(&mut model, &mut w);
                let mut fresh = win();
                let rows: Vec<_> = w.rows().iter().map(|r| r.row.clone()).collect();
                fresh.apply(&d(DeltaKind::WindowSnapshot { window: W, rev: Rev(1), rows: Arc::from(rows), stale: false }));
                let a: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
                let b: Vec<bool> = fresh.rows().iter().map(|r| r.starts_group).collect();
                prop_assert_eq!(a, b);
                let a: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
                let b: Vec<bool> = fresh.rows().iter().map(|r| r.starts_day).collect();
                prop_assert_eq!(a, b);
            }
        }
    }
}
