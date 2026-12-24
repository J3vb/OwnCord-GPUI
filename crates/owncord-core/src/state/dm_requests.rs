//! The viewer's DM message requests (api.md "Message Requests"; protocol.md
//! `dm_request`): the first message from a sender the viewer does not yet
//! trust waits here instead of opening a DM. `GET /api/v1/dm-requests` is
//! the source of truth and is read at every connection (the frame is
//! unsequenced and never replayed); `dm_request` frames change the list
//! live and a decision's answer removes its request at once.
//!
//! Only waiting (`pending`) requests are held: a frame of any other state
//! (accepted, ignored, deleted, blocked, or one this build does not know)
//! removes the row, as the current client's store does. A request never
//! enters the DM list, the unread counters or the alerts.
//!
//! **Races (D-135).** A read lands only if it is still the newest one begun
//! (a reconnect's read supersedes an older one), and a request a frame or
//! decision touched after the read began keeps that word: the read is a
//! snapshot taken before the frame, so it must not bring back a request
//! the frame removed or drop one the frame added.

use super::*;
use crate::delta::DeltaKind;
use crate::rows::{InboxState, RequestRow};
use owncord_proto::DmRequestId;
use owncord_proto::payloads::{DmRequest, DmRequestItem, DmRequestList};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A started inbox read ([`RequestState::begin_read`]): hand it back with
/// the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestRead {
    seq: u64,
    rev: u64,
}

/// The waiting requests of one session.
#[derive(Debug, Default)]
pub struct RequestState {
    rows: BTreeMap<DmRequestId, Arc<RequestRow>>,
    /// Bumped by every frame and decision answer.
    rev: u64,
    /// The `rev` at which a frame or decision last touched each request.
    touched: BTreeMap<DmRequestId, u64>,
    /// Bumped by every read begun: only the newest one lands.
    read_seq: u64,
    inbox: InboxState,
}

/// Newest first: ids only grow, so id order is creation order.
fn newest_first(a: &Arc<RequestRow>, b: &Arc<RequestRow>) -> std::cmp::Ordering {
    b.id.cmp(&a.id)
}

impl RequestState {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// The waiting requests, newest first.
    pub fn list(&self) -> Arc<[Arc<RequestRow>]> {
        let mut rows: Vec<Arc<RequestRow>> = self.rows.values().cloned().collect();
        rows.sort_by(newest_first);
        rows.into()
    }

    /// One request.
    pub fn get(&self, id: DmRequestId) -> Option<&Arc<RequestRow>> {
        self.rows.get(&id)
    }

    /// How many requests wait.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether none waits.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Starts an inbox read: it supersedes every read begun before it, and
    /// frames from now on outrank what it brings.
    pub fn begin_read(&mut self) -> RequestRead {
        self.read_seq += 1;
        // A list that is on screen stays there while it is read again.
        if self.inbox == InboxState::Failed {
            self.inbox = InboxState::Reading;
        }
        RequestRead {
            seq: self.read_seq,
            rev: self.rev,
        }
    }

    /// Where the list stands.
    pub fn inbox(&self) -> InboxState {
        self.inbox
    }

    /// An inbox read failed; only the newest one counts.
    pub fn read_failed(&mut self, read: RequestRead) {
        if read.seq == self.read_seq {
            self.inbox = InboxState::Failed;
        }
    }

    /// An inbox read finished. A read that is no longer the newest is
    /// dropped; otherwise the snapshot replaces the list, except for a
    /// request a frame or decision touched since the read began (that word
    /// is newer than the snapshot). Answers whether the list changed.
    pub fn apply_list(&mut self, read: RequestRead, items: &[DmRequestItem]) -> bool {
        if read.seq != self.read_seq {
            return false;
        }
        self.inbox = InboxState::Ready;
        let newer = |touched: &BTreeMap<DmRequestId, u64>, id: DmRequestId| {
            touched.get(&id).is_some_and(|at| *at > read.rev)
        };
        let mut next: BTreeMap<DmRequestId, Arc<RequestRow>> = self
            .rows
            .iter()
            .filter(|(id, _)| newer(&self.touched, **id))
            .map(|(id, row)| (*id, Arc::clone(row)))
            .collect();
        for item in items {
            if newer(&self.touched, item.id) {
                continue;
            }
            let row = RequestRow::from_item(item);
            let kept = match self.rows.get(&item.id) {
                Some(old) if **old == row => Arc::clone(old),
                _ => Arc::new(row),
            };
            next.insert(item.id, kept);
        }
        // What the read has seen no longer needs a mark: any later read
        // begins at a newer revision still.
        self.touched.retain(|_, at| *at > read.rev);
        let changed = next.len() != self.rows.len()
            || next
                .iter()
                .any(|(id, row)| self.rows.get(id).is_none_or(|old| !Arc::ptr_eq(old, row)));
        self.rows = next;
        changed
    }

    /// A `dm_request` frame: `pending` adds or refreshes the request, any
    /// other state removes it. Answers whether the list changed.
    pub fn apply_frame(&mut self, f: &DmRequest) -> bool {
        self.touch(f.id);
        if !f.state.is_pending() {
            return self.rows.remove(&f.id).is_some();
        }
        let mut row = RequestRow::from_frame(f);
        if let Some(old) = self.rows.get(&f.id) {
            // A refresh without the held message keeps the one already known.
            if row.preview.is_none() {
                row.preview.clone_from(&old.preview);
            }
            if **old == row {
                return false;
            }
        }
        self.rows.insert(f.id, Arc::new(row));
        true
    }

    /// The server took a decision on `id`: the request is no longer
    /// waiting, as if its frame had arrived. Answers whether it was held.
    pub fn apply_decided(&mut self, id: DmRequestId) -> bool {
        self.touch(id);
        self.rows.remove(&id).is_some()
    }

    fn touch(&mut self, id: DmRequestId) {
        self.rev += 1;
        self.touched.insert(id, self.rev);
    }
}

impl DomainState {
    // ----- DM message requests ---------------------------------------------

    /// The waiting message requests, newest first.
    pub fn request_list(&self) -> Arc<[Arc<RequestRow>]> {
        self.requests.list()
    }

    /// One waiting request.
    pub fn request(&self, id: DmRequestId) -> Option<Arc<RequestRow>> {
        self.requests.get(id).cloned()
    }

    /// Starts a `GET /dm-requests` read (every connection: the frame is
    /// not replayed). It supersedes every read begun before it.
    pub fn begin_request_read(&mut self) -> (RequestRead, Vec<DeltaKind>) {
        let was = self.requests.inbox();
        let read = self.requests.begin_read();
        (read, self.inbox_delta(was))
    }

    /// The inbox read failed.
    pub fn request_read_failed(&mut self, read: RequestRead) -> Vec<DeltaKind> {
        let was = self.requests.inbox();
        self.requests.read_failed(read);
        self.inbox_delta(was)
    }

    fn inbox_delta(&self, was: InboxState) -> Vec<DeltaKind> {
        let state = self.requests.inbox();
        if state == was {
            Vec::new()
        } else {
            vec![DeltaKind::DmInboxChanged { state }]
        }
    }

    /// The inbox read finished: see [`RequestState::apply_list`].
    pub fn apply_request_list(
        &mut self,
        read: RequestRead,
        list: &DmRequestList,
    ) -> Vec<DeltaKind> {
        let was = self.requests.inbox();
        let changed = self.requests.apply_list(read, &list.requests);
        let mut out = self.requests_delta(changed);
        out.extend(self.inbox_delta(was));
        out
    }

    /// A `dm_request` frame.
    pub fn apply_dm_request(&mut self, f: &DmRequest) -> Vec<DeltaKind> {
        let changed = self.requests.apply_frame(f);
        self.requests_delta(changed)
    }

    /// The server took a decision on `id` (its 200): the request no longer
    /// waits, whatever frame follows.
    pub fn apply_request_decided(&mut self, id: DmRequestId) -> Vec<DeltaKind> {
        let changed = self.requests.apply_decided(id);
        self.requests_delta(changed)
    }

    fn requests_delta(&self, changed: bool) -> Vec<DeltaKind> {
        if changed {
            vec![DeltaKind::DmRequestsChanged {
                requests: self.requests.list(),
            }]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests;
