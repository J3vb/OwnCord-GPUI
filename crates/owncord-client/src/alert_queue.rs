//! The alert inputs of every session, queued for the UI thread (design note
//! `docs/architecture-notes/platform.md` section 5). Sessions offer from
//! their reducers and never wait; the app drains after a pump turn that left
//! no deltas waiting and runs the per-session
//! [`crate::notify::AlertPolicy`].

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use owncord_core::{AlertSink, LiveAlert};
use owncord_proto::SessionId;

/// Most inputs waiting; past it the oldest is dropped (a notification late
/// by a full queue is worth less than a current one).
pub const ALERT_QUEUE: usize = 256;

#[derive(Default)]
struct State {
    queue: VecDeque<(SessionId, LiveAlert)>,
    /// Sessions being torn down: their inputs are refused.
    closed: HashSet<SessionId>,
}

/// A bounded queue of alert inputs shared by every session.
pub struct AlertQueue {
    state: Mutex<State>,
    dropped: AtomicU64,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for AlertQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertQueue")
            .field("dropped", &self.dropped())
            .finish_non_exhaustive()
    }
}

impl AlertQueue {
    /// An empty queue that calls `wake` after every offer; `wake` must not
    /// block.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::new(State::default()),
            dropped: AtomicU64::new(0),
            wake: Box::new(wake),
        }
    }

    /// Everything queued, oldest first.
    pub fn take_all(&self) -> VecDeque<(SessionId, LiveAlert)> {
        std::mem::take(&mut self.lock().queue)
    }

    /// Refuses `session`'s inputs from now on and drops those queued.
    pub fn close_gate(&self, session: SessionId) {
        let mut st = self.lock();
        st.closed.insert(session);
        st.queue.retain(|(s, _)| *s != session);
    }

    /// Inputs dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AlertSink for AlertQueue {
    fn offer(&self, session: SessionId, alert: LiveAlert) {
        {
            let mut st = self.lock();
            if st.closed.contains(&session) {
                return;
            }
            if st.queue.len() >= ALERT_QUEUE {
                st.queue.pop_front();
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            st.queue.push_back((session, alert));
        }
        (self.wake)();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use owncord_proto::ChannelId;

    fn sid(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn rise(c: i64) -> LiveAlert {
        LiveAlert::MentionCount {
            channel: ChannelId::new(c).unwrap(),
            previous: 0,
            count: 1,
        }
    }

    fn channels(q: &AlertQueue) -> Vec<(u64, i64)> {
        q.take_all()
            .into_iter()
            .map(|(s, a)| match a {
                LiveAlert::MentionCount { channel, .. } => (s.get(), channel.get()),
                _ => panic!("unexpected alert"),
            })
            .collect()
    }

    #[test]
    fn a_full_queue_drops_the_oldest_and_wakes_each_time() {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = Arc::clone(&woken);
        let q = AlertQueue::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        });
        let total = ALERT_QUEUE + 2;
        for c in 1..=total {
            q.offer(sid(1), rise(i64::try_from(c).unwrap()));
        }
        assert_eq!(woken.load(Ordering::Relaxed), total);
        assert_eq!(q.dropped(), 2);
        let got = channels(&q);
        assert_eq!(got.len(), ALERT_QUEUE);
        assert_eq!(got.first(), Some(&(1, 3)));
        assert!(q.take_all().is_empty());
    }

    #[test]
    fn a_closed_session_is_refused_and_its_queue_dropped() {
        let q = AlertQueue::new(|| {});
        q.offer(sid(1), rise(1));
        q.offer(sid(2), rise(2));
        q.close_gate(sid(1));
        q.offer(sid(1), rise(3));
        assert_eq!(channels(&q), [(2, 2)]);
    }
}
