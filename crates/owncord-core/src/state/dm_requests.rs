//! The message request inbox in the domain state.

use super::*;
use crate::delta::DeltaKind;
use crate::dm_requests::RequestRead;
use crate::rows::{InboxState, RequestRow};
use owncord_proto::DmRequestId;
use owncord_proto::payloads::{DmRequest, DmRequestList};
use std::sync::Arc;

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
