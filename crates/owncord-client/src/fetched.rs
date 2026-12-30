//! Answers fetched once per (session, key), however often a view asks: the
//! previews of pages on other sites (D-211) and the text of attached files.
//!
//! - One fetch per key; its answer or its failure stays until the session
//!   ends, so nothing is fetched again on the next frame. A failure is tried
//!   again by [`Fetches::retry`], and a network failure also after a
//!   reconnect ([`Fetches::retry_unavailable`]).
//! - A session runs few fetches at once; the least recently read settled
//!   entry goes first when the cache is full.
//! - Ending a session drops its entries and cancels its fetches; a fetch
//!   that finishes after that is thrown away. A fetch that panics settles
//!   as unavailable.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_proto::SessionId;
use owncord_transport::Failure;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

/// An answer's state for a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched<V> {
    /// Being fetched.
    Loading,
    /// The answer.
    Ready(V),
    /// No answer: refused, unreachable, or the session ended.
    Failed(Failure),
}

/// How much one cache keeps and runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// Most entries kept; past it the least recently read settled one is
    /// forgotten (and fetched again if it is asked for again). Fetches in
    /// flight are never forgotten.
    pub max_entries: usize,
    /// The fetches one session runs at once.
    pub per_session: usize,
}

/// Ended sessions remembered, newest last, so a late redraw of one starts
/// no fetch; older ones are no longer drawn.
const MAX_ENDED: usize = 64;

pub(crate) type Key = (SessionId, Arc<str>);

pub(crate) struct Entry<V> {
    state: Fetched<V>,
    /// When its fetch started, by the clock: a fetch settles its own entry
    /// only, never one started after a forget.
    started: u64,
    used: u64,
}

struct Live {
    cancel: CancellationToken,
    permits: Arc<Semaphore>,
}

pub(crate) struct State<V> {
    pub(crate) entries: HashMap<Key, Entry<V>>,
    /// Keys by last use, oldest first.
    order: BTreeMap<u64, Key>,
    clock: u64,
    sessions: HashMap<SessionId, Live>,
    ended: VecDeque<SessionId>,
}

impl<V: Clone> State<V> {
    fn ended(&self, session: SessionId) -> bool {
        self.ended.contains(&session)
    }

    /// The state of `key`, marked as used now.
    fn read(&mut self, key: &Key) -> Option<Fetched<V>> {
        self.clock += 1;
        let entry = self.entries.get_mut(key)?;
        self.order.remove(&entry.used);
        entry.used = self.clock;
        self.order.insert(self.clock, key.clone());
        Some(entry.state.clone())
    }

    /// Adds `key` as loading, first forgetting the least recently used
    /// settled entries while the cache is full; returns when it started.
    fn start(&mut self, key: Key, max: usize) -> u64 {
        while self.entries.len() >= max {
            let oldest = self
                .order
                .iter()
                .find(|(_, k)| {
                    self.entries
                        .get(*k)
                        .is_some_and(|e| !matches!(e.state, Fetched::Loading))
                })
                .map(|(&used, _)| used);
            let Some(used) = oldest else {
                break;
            };
            if let Some(k) = self.order.remove(&used) {
                self.entries.remove(&k);
            }
        }
        self.clock += 1;
        self.order.insert(self.clock, key.clone());
        self.entries.insert(
            key,
            Entry {
                state: Fetched::Loading,
                started: self.clock,
                used: self.clock,
            },
        );
        self.clock
    }

    /// Settles the fetch of `key` started at `started`, unless its session
    /// ended or the entry is gone.
    fn settle(&mut self, (key, started): &(Key, u64), state: Fetched<V>) {
        if self.ended(key.0) {
            return;
        }
        if let Some(e) = self.entries.get_mut(key)
            && e.started == *started
        {
            e.state = state;
        }
    }

    fn remove_where(&mut self, mut drop_it: impl FnMut(&Key, &Fetched<V>) -> bool) {
        let order = &mut self.order;
        self.entries.retain(|k, e| {
            let gone = drop_it(k, &e.state);
            if gone {
                order.remove(&e.used);
            }
            !gone
        });
    }
}

struct Inner<V> {
    state: Mutex<State<V>>,
    ready: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
    limits: Limits,
}

impl<V: Clone> Inner<V> {
    fn lock(&self) -> MutexGuard<'_, State<V>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tick(&self) {
        self.ready.send_modify(|n| *n = n.wrapping_add(1));
    }
}

/// A fetch in flight: dropped without settling (its task panicked or was
/// dropped), it settles the entry as unavailable, so it never stays
/// loading.
struct Pending<V: Clone> {
    inner: Arc<Inner<V>>,
    key: Option<(Key, u64)>,
}

impl<V: Clone> Pending<V> {
    fn finish(mut self, state: Fetched<V>) {
        if let Some(key) = self.key.take() {
            self.inner.lock().settle(&key, state);
            self.inner.tick();
        }
    }
}

impl<V: Clone> Drop for Pending<V> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.inner
                .lock()
                .settle(&key, Fetched::Failed(Failure::Unavailable));
            self.inner.tick();
        }
    }
}

/// The cache. Cheap to clone.
pub(crate) struct Fetches<V> {
    inner: Arc<Inner<V>>,
}

impl<V> Clone for Fetches<V> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<V: Clone + Send + 'static> Fetches<V> {
    pub(crate) fn new(limits: Limits, runtime: tokio::runtime::Handle) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    entries: HashMap::new(),
                    order: BTreeMap::new(),
                    clock: 0,
                    sessions: HashMap::new(),
                    ended: VecDeque::new(),
                }),
                ready: watch::channel(0).0,
                runtime,
                limits,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn lock(&self) -> MutexGuard<'_, State<V>> {
        self.inner.lock()
    }

    /// Counts up each time an answer arrived or failed.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.ready.subscribe()
    }

    /// The answer for `key` in `session`; starts `fetch` when there is none.
    pub(crate) fn get<F>(
        &self,
        session: SessionId,
        key: &str,
        fetch: impl FnOnce() -> F,
    ) -> Fetched<V>
    where
        F: Future<Output = Result<V, Failure>> + Send + 'static,
    {
        let mut st = self.inner.lock();
        let key: Key = (session, Arc::from(key));
        if let Some(found) = st.read(&key) {
            return found;
        }
        if st.ended(session) {
            return Fetched::Failed(Failure::Unavailable);
        }
        let limits = self.inner.limits;
        let started = st.start(key.clone(), limits.max_entries.max(1));
        let live = st.sessions.entry(session).or_insert_with(|| Live {
            cancel: CancellationToken::new(),
            permits: Arc::new(Semaphore::new(limits.per_session)),
        });
        let (cancel, permits) = (live.cancel.clone(), Arc::clone(&live.permits));
        drop(st);
        let inner = Arc::clone(&self.inner);
        let fetch = fetch();
        // detached: ends with the fetch or the session; `Pending` turns a panic into a
        // failed answer.
        self.inner.runtime.spawn(async move {
            let pending = Pending {
                inner,
                key: Some((key, started)),
            };
            let fetch = async {
                let _permit = permits.acquire().await.ok()?;
                Some(fetch.await)
            };
            let outcome = tokio::select! {
                () = cancel.cancelled() => None,
                r = fetch => r,
            };
            pending.finish(match outcome {
                Some(Ok(v)) => Fetched::Ready(v),
                Some(Err(f)) => Fetched::Failed(f),
                None => Fetched::Failed(Failure::Unavailable),
            });
        });
        Fetched::Loading
    }

    /// Forgets the failure of `key` in `session`, so the next
    /// [`get`](Self::get) fetches it once more; an answer or a fetch in
    /// flight stays.
    pub(crate) fn retry(&self, session: SessionId, key: &str) {
        let key: Key = (session, Arc::from(key));
        self.inner
            .lock()
            .remove_where(|k, s| *k == key && matches!(s, Fetched::Failed(_)));
        self.inner.tick();
    }

    /// Forgets `session`'s network failures, so they are fetched again: call
    /// when the session reconnects.
    pub(crate) fn retry_unavailable(&self, session: SessionId) {
        self.inner.lock().remove_where(|(s, _), e| {
            *s == session
                && matches!(
                    e,
                    Fetched::Failed(Failure::Unavailable | Failure::ExpiredHandle)
                )
        });
        self.inner.tick();
    }

    /// Drops everything of `session` and cancels its fetches. Nothing of it
    /// is fetched again.
    pub(crate) fn end_session(&self, session: SessionId) {
        let mut st = self.inner.lock();
        if !st.ended(session) {
            st.ended.push_back(session);
            if st.ended.len() > MAX_ENDED {
                st.ended.pop_front();
            }
        }
        if let Some(live) = st.sessions.remove(&session) {
            live.cancel.cancel();
            live.permits.close();
        }
        st.remove_where(|(s, _), _| *s == session);
    }

    /// Drops every answer and cancels the fetches. They are fetched again
    /// once asked for again.
    pub(crate) fn forget_all(&self) {
        let mut st = self.inner.lock();
        for (_, live) in st.sessions.drain() {
            live.cancel.cancel();
            live.permits.close();
        }
        st.remove_where(|_, _| true);
        drop(st);
        self.inner.tick();
    }
}
