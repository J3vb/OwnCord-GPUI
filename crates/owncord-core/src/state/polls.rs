//! Reducers for polls (see [`crate::polls`]).

use std::sync::Arc;

use owncord_proto::MessageId;
use owncord_proto::payloads::{PollUpdate, PollVoteOk};

use super::{DomainState, RecentChange, Window};
use crate::delta::{DeltaKind, WindowKey};
use crate::polls::PollRow;
use crate::rows::MessageRow;

/// Applies `f` to the row's poll; whether that changed it.
fn change_poll(row: &mut MessageRow, f: impl Fn(&mut PollRow)) -> bool {
    let Some(old) = &row.poll else {
        return false;
    };
    let mut poll = (**old).clone();
    f(&mut poll);
    let changed = poll != **old;
    if changed {
        row.poll = Some(Arc::new(poll));
    }
    changed
}

/// A `poll_update` kept for the page reads that are running; `mine` when the
/// viewer is the voter.
pub(super) fn update_row(row: &mut MessageRow, u: &PollUpdate, mine: bool) -> bool {
    change_poll(row, |p| p.update(u, mine))
}

impl Window {
    /// `row`, as just read, with the votes the row it replaces already has.
    pub(super) fn keep_newer_poll(&self, id: MessageId, row: &mut MessageRow) {
        let held = self.rows.get(&id).or_else(|| self.held_live.get(&id));
        if let Some(held) = held.and_then(|r| r.poll.as_deref()) {
            change_poll(row, |p| p.keep_newer(held));
        }
    }
}

impl DomainState {
    /// `poll_update`: a poll's counts, its end, and the viewer's own answers
    /// when they are the voter (on this device or another).
    pub fn apply_poll_update(&mut self, u: &PollUpdate) -> Vec<DeltaKind> {
        let mine = u.user_id.is_some() && u.user_id == self.me.as_ref().map(|me| me.id);
        let w = WindowKey(u.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        win.remember(RecentChange::Poll(Arc::new(u.clone()), mine));
        win.change_row(u.message_id, |row| update_row(row, u, mine))
            .map(|row| DeltaKind::MessageReplaced { window: w, row })
            .into_iter()
            .collect()
    }

    /// `poll_vote_ok`: the viewer's stored answers. It names no channel.
    pub fn apply_poll_vote_ok(&mut self, ok: &PollVoteOk) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for (w, win) in &mut self.windows {
            let row = win.change_row(ok.message_id, |row| {
                change_poll(row, |p| p.pick(ok.version, &ok.answer_ids))
            });
            if let Some(row) = row {
                out.push(DeltaKind::MessageReplaced { window: *w, row });
            }
        }
        out
    }
}
