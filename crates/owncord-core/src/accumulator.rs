//! The coalescing `DeltaAccumulator` (sections 3.2 and 4.4) and the
//! reference applier [`DeltaView`].
//!
//! The reducer pushes [`DeltaGroup`]s; the UI pump swaps everything out in
//! O(1) with [`DeltaAccumulator::take_all`]. A push never blocks and never
//! fails: merging keeps the pending set small, and a window with more than
//! [`WINDOW_OVERFLOW_ROWS`] pending rows is reported so the reducer can
//! replace them with a `WindowSnapshot` built from its own state.
//!
//! Merge table (per key, same session; everything else keeps order):
//!
//! | Earlier | Later (same key) | Result |
//! | --- | --- | --- |
//! | Appended/Prepended(row) | Replaced(row') | Appended/Prepended(row') |
//! | Appended/Prepended(row) | Removed | both dropped |
//! | Replaced | Replaced' | Replaced' |
//! | Replaced | Removed | Removed |
//! | any message delta for a window | WindowSnapshot (rev >= its rev) | snapshot only |
//! | HistoryChanged | HistoryChanged (same window) | last write wins |
//! | JumpTarget | JumpTarget (same window) | last write wins |
//! | any delta for a channel | ChannelRemoved | ChannelRemoved only |
//! | Member/Presence change for a user | MemberRemoved | MemberRemoved only |
//! | any member, presence or member snapshot delta | MembersSnapshot | MembersSnapshot only |
//! | Presence/Typing | Presence/Typing | last write wins |
//! | SlowModeStarted | SlowModeStarted (same channel) | last write wins |
//! | UnreadChanged | UnreadChanged (same channel) | last write wins |
//! | a whole-value kind (roles, timeouts, voice roster, policies, sidebar pins, categories, emoji, stickers, DM requests, their state) | the same kind | last write wins |
//! | DmsChanged | DmsChanged | last write wins |
//! | anything for a session | SessionEnded | SessionEnded only |
//!
//! `MessagesUnloaded` never merges; it is a barrier for later replaces and
//! removes of its keys.
//!
//! A `WindowSnapshot` moves a pending `JumpTarget` of its window behind
//! itself (a jump is answered after its rows), or drops it when the
//! snapshot no longer holds the message it found. It does not drop a
//! pending `HistoryChanged`: it carries
//! no edges of its own. That includes the overflow snapshot the session
//! builds for a window with too many pending rows, which does not re-send
//! edges, so the pending ones must survive it.
//!
//! Merging may empty an earlier group; empty groups are dropped. Groups are
//! never split or reordered, so a `ready` diff is never half-applied.

use crate::delta::{Delta, DeltaGroup, DeltaKind, JumpLanding, WindowKey};
use owncord_proto::SessionId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::rows::{MessageKey, MessageRow};

mod shared;
mod view;

pub use shared::{DeltaSink, PushOutcome, SharedAccumulator};
pub use view::DeltaView;

/// Pending rows for one window above which the reducer replaces them with
/// a snapshot (section 4.4).
pub const WINDOW_OVERFLOW_ROWS: usize = 2_000;

/// The coalescing accumulator. Not synchronised: the client wraps it in a
/// mutex held only for a push or a swap, never across `.await`.
#[derive(Debug, Default)]
pub struct DeltaAccumulator {
    groups: VecDeque<DeltaGroup>,
    pending_rows: HashMap<(SessionId, WindowKey), usize>,
    ended: HashSet<SessionId>,
    gated: HashSet<SessionId>,
    merged: u64,
}

impl DeltaAccumulator {
    /// An empty accumulator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pending groups.
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Whether nothing is pending.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Deltas removed by merging so far (a counter for diagnostics).
    pub fn merged_count(&self) -> u64 {
        self.merged
    }

    /// Takes every pending group, oldest first (an O(1) swap).
    pub fn take_all(&mut self) -> VecDeque<DeltaGroup> {
        self.pending_rows.clear();
        std::mem::take(&mut self.groups)
    }

    /// Closes the routing gate of `session` (teardown step 1): from now on
    /// only its `SessionEnded` barrier is accepted. Pending groups stay;
    /// the barrier removes them.
    pub fn close_gate(&mut self, session: SessionId) {
        self.gated.insert(session);
    }

    /// Queues `group`, merging it with pending deltas of the same session.
    /// A group for a session that already pushed `SessionEnded`, or whose
    /// gate is closed (unless it is the barrier), is dropped.
    pub fn push(&mut self, group: DeltaGroup) -> PushOutcome {
        let session = group.session_id;
        let barrier = !group.deltas.is_empty()
            && group
                .deltas
                .iter()
                .all(|d| matches!(d.kind, DeltaKind::SessionEnded));
        if self.ended.contains(&session) || (self.gated.contains(&session) && !barrier) {
            return PushOutcome {
                dropped: true,
                ..PushOutcome::default()
            };
        }
        let mut outcome = PushOutcome::default();
        self.groups.push_back(DeltaGroup {
            session_id: session,
            rev: group.rev,
            deltas: Vec::with_capacity(group.deltas.len()),
        });
        for delta in group.deltas {
            if let Some(w) = self.add(delta)
                && !outcome.overflowed.contains(&w)
            {
                outcome.overflowed.push(w);
            }
        }
        let before = self.groups.len();
        // The new (last) group may also be empty if every delta merged away.
        self.groups.retain(|g| !g.deltas.is_empty());
        let removed = before.saturating_sub(self.groups.len());
        self.merged = self
            .merged
            .saturating_add(u64::try_from(removed).unwrap_or(0));
        outcome
    }

    /// Adds one delta to the last group after applying the merge table.
    /// Returns the window when it passed the overflow mark.
    fn add(&mut self, delta: Delta) -> Option<WindowKey> {
        let s = delta.session_id;
        let mut keep = true;
        let mut requeue = None;
        match &delta.kind {
            DeltaKind::SessionEnded => {
                self.remove_where(|d| d.session_id == s);
                self.pending_rows.retain(|(sid, _), _| *sid != s);
                self.ended.insert(s);
            }
            DeltaKind::WindowSnapshot {
                window, rev, rows, ..
            } => {
                let (w, r) = (*window, *rev);
                let jump = self.take_jump(s, w);
                self.remove_where(|d| {
                    d.session_id == s
                        && d.kind.window() == Some(w)
                        && d.rev <= r
                        && !matches!(d.kind, DeltaKind::HistoryChanged { .. })
                });
                self.pending_rows.remove(&(s, w));
                // A jump is answered after its rows: it moves behind the
                // snapshot, and goes when the snapshot no longer holds a
                // message it found.
                requeue = jump.filter(|j| match j.kind {
                    DeltaKind::JumpTarget {
                        message,
                        landing: JumpLanding::Found,
                        ..
                    } => rows.iter().any(|row| row.server_id() == Some(message)),
                    _ => true,
                });
            }
            DeltaKind::ChannelRemoved { channel } => {
                let c = *channel;
                self.remove_where(|d| d.session_id == s && d.kind.channel() == Some(c));
                self.pending_rows
                    .retain(|(sid, w), _| !(*sid == s && w.0 == c));
            }
            DeltaKind::MemberRemoved { user } => {
                let u = *user;
                self.remove_where(|d| d.session_id == s && d.kind.user() == Some(u));
            }
            DeltaKind::MembersSnapshot { .. } => {
                self.remove_where(|d| d.session_id == s && d.kind.is_member_list());
            }
            k if k.is_whole_value() => {
                let d = std::mem::discriminant(k);
                self.remove_where(|x| x.session_id == s && std::mem::discriminant(&x.kind) == d);
            }
            DeltaKind::DmsChanged { .. } => {
                self.remove_where(|d| {
                    d.session_id == s && matches!(d.kind, DeltaKind::DmsChanged { .. })
                });
            }
            DeltaKind::UnreadChanged { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::UnreadChanged { channel, .. } if *channel == c)
                });
            }
            DeltaKind::PresenceChanged { user, .. } => {
                let u = *user;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::PresenceChanged { user, .. } if *user == u)
                });
            }
            DeltaKind::TypingChanged { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::TypingChanged { channel, .. } if *channel == c)
                });
            }
            DeltaKind::SlowModeStarted { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::SlowModeStarted { channel, .. } if *channel == c)
                });
            }
            DeltaKind::HistoryChanged { window, .. } => {
                let w = *window;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::HistoryChanged { window, .. } if *window == w)
                });
            }
            DeltaKind::JumpTarget { window, .. } => {
                let w = *window;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::JumpTarget { window, .. } if *window == w)
                });
            }
            DeltaKind::MessageReplaced { window, row } => {
                keep = !self.merge_replaced(s, *window, row);
            }
            DeltaKind::MessageRemoved { window, key } => {
                keep = !self.merge_removed(s, *window, *key);
            }
            _ => {}
        }
        let mut overflow = None;
        if let DeltaKind::MessagesAppended { window, rows }
        | DeltaKind::MessagesPrepended { window, rows } = &delta.kind
        {
            let count = self.pending_rows.entry((s, *window)).or_insert(0);
            *count = count.saturating_add(rows.len());
            if *count > WINDOW_OVERFLOW_ROWS {
                overflow = Some(*window);
            }
        }
        if keep {
            if let Some(last) = self.groups.back_mut() {
                last.deltas.push(delta);
                last.deltas.extend(requeue);
            }
        } else {
            self.merged = self.merged.saturating_add(1);
        }
        overflow
    }

    /// Takes the pending jump answer of window `w`, if any.
    fn take_jump(&mut self, s: SessionId, w: WindowKey) -> Option<Delta> {
        let is_jump = |d: &Delta| {
            d.session_id == s
                && matches!(&d.kind, DeltaKind::JumpTarget { window, .. } if *window == w)
        };
        for g in self.groups.iter_mut().rev() {
            if let Some(ix) = g.deltas.iter().position(is_jump) {
                return Some(g.deltas.remove(ix));
            }
        }
        None
    }

    fn remove_where(&mut self, mut pred: impl FnMut(&Delta) -> bool) {
        for g in &mut self.groups {
            let before = g.deltas.len();
            g.deltas.retain(|d| !pred(d));
            let removed = before.saturating_sub(g.deltas.len());
            self.merged = self
                .merged
                .saturating_add(u64::try_from(removed).unwrap_or(0));
        }
    }

    /// Finds the latest pending delta that touches `key` in `window`.
    /// Returns (group index, delta index) or `None` when a barrier (a
    /// snapshot of the window, or an echo reconciliation of that key) comes
    /// first or nothing touches it.
    fn latest_touching(
        &self,
        s: SessionId,
        window: WindowKey,
        key: MessageKey,
    ) -> Option<(usize, usize)> {
        for (gi, g) in self.groups.iter().enumerate().rev() {
            for (di, d) in g.deltas.iter().enumerate().rev() {
                if d.session_id != s || d.kind.window() != Some(window) {
                    continue;
                }
                match &d.kind {
                    DeltaKind::MessagesAppended { rows, .. }
                    | DeltaKind::MessagesPrepended { rows, .. } => {
                        if rows.iter().any(|r| r.key == key) {
                            return Some((gi, di));
                        }
                    }
                    DeltaKind::MessageReplaced { row, .. } => {
                        if row.key == key {
                            return Some((gi, di));
                        }
                    }
                    DeltaKind::MessageRemoved { key: k, .. } => {
                        if *k == key {
                            return None;
                        }
                    }
                    DeltaKind::EchoReconciled { local, row, .. } => {
                        // Where the confirmed row goes depends on the rows
                        // with lower ids being there (G-775).
                        let placed_by = matches!(
                            (key, row.server_id()),
                            (MessageKey::Server(k), Some(id)) if k < id
                        );
                        if placed_by || row.key == key || MessageKey::Local(*local) == key {
                            return None;
                        }
                    }
                    DeltaKind::MessagesUnloaded { keys, .. } => {
                        if keys.contains(&key) {
                            return None;
                        }
                    }
                    DeltaKind::WindowSnapshot { .. } => return None,
                    _ => {}
                }
            }
        }
        None
    }

    /// Returns `true` when `row` was merged into an earlier delta.
    fn merge_replaced(&mut self, s: SessionId, window: WindowKey, row: &Arc<MessageRow>) -> bool {
        let Some((gi, di)) = self.latest_touching(s, window, row.key) else {
            return false;
        };
        let Some(d) = self.groups.get_mut(gi).and_then(|g| g.deltas.get_mut(di)) else {
            return false;
        };
        match &mut d.kind {
            DeltaKind::MessagesAppended { rows, .. }
            | DeltaKind::MessagesPrepended { rows, .. } => {
                if let Some(slot) = rows.iter_mut().find(|r| r.key == row.key) {
                    *slot = Arc::clone(row);
                }
                true
            }
            DeltaKind::MessageReplaced { .. } => {
                if let Some(g) = self.groups.get_mut(gi) {
                    g.deltas.remove(di);
                    self.merged = self.merged.saturating_add(1);
                }
                false
            }
            _ => false,
        }
    }

    /// Returns `true` when the removal cancelled an earlier append.
    fn merge_removed(&mut self, s: SessionId, window: WindowKey, key: MessageKey) -> bool {
        loop {
            let Some((gi, di)) = self.latest_touching(s, window, key) else {
                return false;
            };
            let Some(g) = self.groups.get_mut(gi) else {
                return false;
            };
            let Some(d) = g.deltas.get_mut(di) else {
                return false;
            };
            match &mut d.kind {
                DeltaKind::MessagesAppended { rows, .. }
                | DeltaKind::MessagesPrepended { rows, .. } => {
                    rows.retain(|r| r.key != key);
                    if rows.is_empty() {
                        g.deltas.remove(di);
                    }
                    self.merged = self.merged.saturating_add(1);
                    return true;
                }
                DeltaKind::MessageReplaced { .. } => {
                    g.deltas.remove(di);
                    self.merged = self.merged.saturating_add(1);
                    // An append before the replace may still be pending.
                }
                _ => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests;
