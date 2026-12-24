//! What each delta does to a window's rows.

use std::sync::Arc;

use owncord_client::types::{Delta, DeltaKind, HistoryEdge, JumpLanding, MessageKey, MessageRow};

use super::{JumpTo, ListChange, MessageWindow, WindowRow};
use crate::conversation::blocked_runs::Folds;

impl MessageWindow {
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
                self.regroup(n, true);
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
            DeltaKind::MessageRemoved { key, .. } => match self.position(key) {
                Some(i) => {
                    if let MessageKey::Server(id) = key {
                        self.deleted.insert(*id);
                    }
                    self.remove_at(i);
                    true
                }
                None => false,
            },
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
