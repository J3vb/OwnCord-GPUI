//! The join that waits for its answer, for whoever asked for it: a refused
//! switch leaves the held call, and so the call status, as it was.

use std::sync::atomic::{AtomicU64, Ordering};

use owncord_proto::RequestId;
use tokio::sync::watch;

use super::{State, VoiceOrchestrator};

/// Its request, for the ones who wait.
#[derive(Debug)]
pub(super) struct WaitingJoin {
    request: watch::Sender<Option<RequestId>>,
    /// The generation of `request`, as that of the ownership map.
    published: AtomicU64,
}

impl WaitingJoin {
    pub(super) fn new() -> Self {
        Self {
            request: watch::Sender::new(None),
            published: AtomicU64::new(0),
        }
    }

    pub(super) fn publish(&self, request: Option<RequestId>, generation: u64) {
        self.request.send_if_modified(|r| {
            if generation <= self.published.load(Ordering::Relaxed) {
                return false;
            }
            self.published.store(generation, Ordering::Relaxed);
            std::mem::replace(r, request) != request
        });
    }
}

impl State {
    pub(super) fn waiting_join(&self) -> Option<RequestId> {
        let mut joins = self.sessions.values().filter_map(|s| s.outstanding);
        joins.find(|o| o.attempt == self.attempt).map(|o| o.request)
    }
}

impl VoiceOrchestrator {
    /// Resolves once the join `request` waits for no answer: it was granted,
    /// refused, replaced or given up. The call status says by then whether
    /// its call is held.
    pub(crate) async fn join_answered(&self, request: RequestId) {
        let mut waiting = self.waiting.request.subscribe();
        // The sender lives as long as `self`.
        let _ = waiting.wait_for(|w| *w != Some(request)).await;
    }
}
