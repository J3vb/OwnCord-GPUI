//! `SitePreviews`: previews of pages on other sites, fetched through the
//! external-content broker in the session's partition (UI-20, D-211), so a
//! message row asks once per (session, URL) however often it is drawn.
//!
//! - One fetch per key; its answer, an empty one included, or its failure
//!   stays until the session ends, so a page without metadata is never
//!   fetched again on the next frame. A failure is tried again by
//!   [`SitePreviews::retry`] (the card's Retry), and a network failure also
//!   after a reconnect ([`SitePreviews::retry_unavailable`]).
//! - One fetch per session at a time ([`PER_SESSION`]); the least recently
//!   drawn settled entry goes first when the cache is full.
//! - Ending a session drops its entries and cancels its fetches; a fetch
//!   that finishes after that is thrown away. A fetch that panics settles
//!   as unavailable.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_proto::SessionId;
use owncord_transport::Failure;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

use super::store::{MAX_EXTERNAL_URL_BYTES, MediaFetch};

/// What the broker found on a page: the typed minimum (D-159).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SitePreview {
    /// `og:title`, the page title or an oEmbed title.
    pub title: Option<String>,
    /// `og:description` or `description`.
    pub description: Option<String>,
    /// `og:site_name`.
    pub site_name: Option<String>,
    /// Whether the page names a picture, fetched as
    /// [`super::ImageSource::PreviewImage`].
    pub has_image: bool,
    /// The picture's size as the page states it, when it does.
    pub image_size: Option<(u32, u32)>,
}

/// A preview's state for a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewState {
    /// Being fetched.
    Loading,
    /// The page's answer, which may hold nothing usable.
    Ready(Arc<SitePreview>),
    /// No preview: refused, unreachable, or the session ended.
    Failed(Failure),
}

/// Most entries kept; past it the least recently drawn settled one is
/// forgotten (and fetched again, mostly from the broker's own cache, if it
/// is drawn again). Fetches in flight are never forgotten.
const MAX_ENTRIES: usize = 4096;

/// Preview fetches one session runs at once. The broker lets a partition
/// run 3; the image store's 2 slots for other sites take the rest, so a
/// page that hangs never starves the session's pictures (D-211).
const PER_SESSION: usize = 1;

/// Ended sessions remembered, newest last, so a late redraw of one starts
/// no fetch; older ones are no longer drawn.
const MAX_ENDED: usize = 64;

type Key = (SessionId, Arc<str>);

struct Entry {
    state: PreviewState,
    /// When its fetch started, by the clock: a fetch settles its own entry
    /// only, never one started after a forget.
    started: u64,
    used: u64,
}

struct Live {
    cancel: CancellationToken,
    permits: Arc<Semaphore>,
}

#[derive(Default)]
struct State {
    entries: HashMap<Key, Entry>,
    /// Keys by last use, oldest first.
    order: BTreeMap<u64, Key>,
    clock: u64,
    sessions: HashMap<SessionId, Live>,
    ended: VecDeque<SessionId>,
}

impl State {
    fn ended(&self, session: SessionId) -> bool {
        self.ended.contains(&session)
    }

    /// The state of `key`, marked as used now.
    fn read(&mut self, key: &Key) -> Option<PreviewState> {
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
                        .is_some_and(|e| e.state != PreviewState::Loading)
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
                state: PreviewState::Loading,
                started: self.clock,
                used: self.clock,
            },
        );
        self.clock
    }

    /// Settles the fetch of `key` started at `started`, unless its session
    /// ended or the entry is gone.
    fn settle(&mut self, (key, started): &(Key, u64), state: PreviewState) {
        if self.ended(key.0) {
            return;
        }
        if let Some(e) = self.entries.get_mut(key)
            && e.started == *started
        {
            e.state = state;
        }
    }

    fn remove_where(&mut self, mut drop_it: impl FnMut(&Key, &PreviewState) -> bool) {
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

struct Inner {
    fetch: Arc<dyn MediaFetch>,
    state: Mutex<State>,
    ready: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
    max_entries: usize,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tick(&self) {
        self.ready.send_modify(|n| *n = n.wrapping_add(1));
    }
}

/// A fetch in flight: dropped without settling (its task panicked or was
/// dropped), it settles the entry as unavailable, so it never stays
/// loading.
struct Pending {
    inner: Arc<Inner>,
    key: Option<(Key, u64)>,
}

impl Pending {
    fn finish(mut self, state: PreviewState) {
        if let Some(key) = self.key.take() {
            self.inner.lock().settle(&key, state);
            self.inner.tick();
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.inner
                .lock()
                .settle(&key, PreviewState::Failed(Failure::Unavailable));
            self.inner.tick();
        }
    }
}

/// The preview cache. Cheap to clone.
#[derive(Clone)]
pub struct SitePreviews {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for SitePreviews {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SitePreviews").finish_non_exhaustive()
    }
}

impl SitePreviews {
    /// A cache that fetches through `fetch` and spawns on `runtime`.
    pub fn new(fetch: Arc<dyn MediaFetch>, runtime: tokio::runtime::Handle) -> Self {
        Self::with_max(fetch, runtime, MAX_ENTRIES)
    }

    fn with_max(
        fetch: Arc<dyn MediaFetch>,
        runtime: tokio::runtime::Handle,
        max_entries: usize,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                fetch,
                state: Mutex::new(State::default()),
                ready: watch::channel(0).0,
                runtime,
                max_entries: max_entries.max(1),
            }),
        }
    }

    /// Counts up each time a preview arrived or failed.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.ready.subscribe()
    }

    /// The preview of `url` for `session`; starts its fetch when it has
    /// none. The caller has the user's consent (UI-21).
    pub fn get(&self, session: SessionId, url: &str) -> PreviewState {
        if url.len() > MAX_EXTERNAL_URL_BYTES || !url.starts_with("https://") {
            return PreviewState::Failed(Failure::BlockedDestination);
        }
        let mut st = self.inner.lock();
        let key: Key = (session, Arc::from(url));
        if let Some(found) = st.read(&key) {
            return found;
        }
        if st.ended(session) {
            return PreviewState::Failed(Failure::Unavailable);
        }
        let started = st.start(key.clone(), self.inner.max_entries);
        let live = st.sessions.entry(session).or_insert_with(|| Live {
            cancel: CancellationToken::new(),
            permits: Arc::new(Semaphore::new(PER_SESSION)),
        });
        let (cancel, permits) = (live.cancel.clone(), Arc::clone(&live.permits));
        drop(st);
        let inner = Arc::clone(&self.inner);
        // detached: ends with the fetch or the session; `Pending` turns a panic into a
        // failed preview.
        self.inner.runtime.spawn(async move {
            let pending = Pending {
                inner: Arc::clone(&inner),
                key: Some((key.clone(), started)),
            };
            let fetch = async {
                let _permit = permits.acquire().await.ok()?;
                Some(inner.fetch.preview(session, Arc::clone(&key.1)).await)
            };
            let outcome = tokio::select! {
                () = cancel.cancelled() => None,
                r = fetch => r,
            };
            pending.finish(match outcome {
                Some(Ok(p)) => PreviewState::Ready(Arc::new(p)),
                Some(Err(f)) => PreviewState::Failed(f),
                None => PreviewState::Failed(Failure::Unavailable),
            });
        });
        PreviewState::Loading
    }

    /// Forgets the failure of `url` for `session`, so the next
    /// [`get`](Self::get) fetches it once more; an answer or a fetch in
    /// flight stays.
    pub fn retry(&self, session: SessionId, url: &str) {
        let key: Key = (session, Arc::from(url));
        self.inner
            .lock()
            .remove_where(|k, s| *k == key && matches!(s, PreviewState::Failed(_)));
        self.inner.tick();
    }

    /// Forgets `session`'s network failures, so their previews are fetched
    /// again: call when the session reconnects.
    pub fn retry_unavailable(&self, session: SessionId) {
        self.inner.lock().remove_where(|(s, _), e| {
            *s == session
                && matches!(
                    e,
                    PreviewState::Failed(Failure::Unavailable | Failure::ExpiredHandle)
                )
        });
        self.inner.tick();
    }

    /// Drops everything of `session` and cancels its fetches. Its previews
    /// are never fetched again.
    pub fn end_session(&self, session: SessionId) {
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

    /// Drops every preview and cancels the fetches: the user took the
    /// consent back. They are fetched again once asked for again.
    pub fn forget_all(&self) {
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

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use owncord_testutil::until_and_stays;
    use tokio::sync::Notify;

    use super::super::store::BoxFuture;
    use super::*;

    /// A fake broker: counts fetches, answers `answer`, and holds each
    /// fetch until released when `held`.
    struct Fake {
        answer: Mutex<Result<SitePreview, Failure>>,
        fetches: AtomicUsize,
        in_flight: AtomicUsize,
        most_in_flight: AtomicUsize,
        held: Mutex<bool>,
        gate: Notify,
    }

    impl Fake {
        fn new(answer: Result<SitePreview, Failure>) -> Arc<Self> {
            Arc::new(Self {
                answer: Mutex::new(answer),
                fetches: AtomicUsize::new(0),
                in_flight: AtomicUsize::new(0),
                most_in_flight: AtomicUsize::new(0),
                held: Mutex::new(false),
                gate: Notify::new(),
            })
        }

        fn release(&self) {
            *self.held.lock().unwrap() = false;
            self.gate.notify_waiters();
        }
    }

    impl MediaFetch for Fake {
        fn fetch(
            &self,
            _: SessionId,
            _: String,
            _: u64,
        ) -> BoxFuture<'_, Result<owncord_transport::MediaReply, owncord_transport::TransportError>>
        {
            Box::pin(async { Err(owncord_transport::TransportError::Closed) })
        }

        fn preview(
            &self,
            _: SessionId,
            url: Arc<str>,
        ) -> BoxFuture<'_, Result<SitePreview, Failure>> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            if url.contains("panic") {
                // A panic without its message and backtrace (G-741).
                std::panic::resume_unwind(Box::new("a fetch that panics"));
            }
            Box::pin(async move {
                let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.most_in_flight.fetch_max(now, Ordering::SeqCst);
                loop {
                    let wait = self.gate.notified();
                    if !*self.held.lock().unwrap() {
                        break;
                    }
                    wait.await;
                }
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                self.answer.lock().unwrap().clone()
            })
        }
    }

    fn session(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    const URL: &str = "https://blog.example.org/a";

    async fn settled(s: &SitePreviews, session: SessionId, url: &str) -> PreviewState {
        let mut rx = s.subscribe();
        loop {
            match s.get(session, url) {
                PreviewState::Loading => {
                    tokio::time::timeout(Duration::from_secs(30), rx.changed())
                        .await
                        .unwrap()
                        .unwrap();
                }
                other => return other,
            }
        }
    }

    fn previews(fake: &Arc<Fake>) -> SitePreviews {
        SitePreviews::new(
            Arc::clone(fake) as Arc<dyn MediaFetch>,
            tokio::runtime::Handle::current(),
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_fetch_per_session_and_link() {
        let page = SitePreview {
            title: Some("Self-hosting".into()),
            ..SitePreview::default()
        };
        let fake = Fake::new(Ok(page.clone()));
        *fake.held.lock().unwrap() = true;
        let s = previews(&fake);
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        fake.release();
        assert_eq!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(Arc::new(page))
        );
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
        assert!(matches!(
            settled(&s, session(2), URL).await,
            PreviewState::Ready(_)
        ));
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2, "per session");
        for bad in ["http://blog.example.org/a", "file:///a"] {
            assert_eq!(
                s.get(session(1), bad),
                PreviewState::Failed(Failure::BlockedDestination)
            );
        }
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
    }

    /// Edge case (b): a page with no usable metadata is kept as an empty
    /// answer and never fetched again, however often its row is drawn.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_without_metadata_is_fetched_once() {
        let fake = Fake::new(Ok(SitePreview::default()));
        let s = previews(&fake);
        assert_eq!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(Arc::new(SitePreview::default()))
        );
        for _ in 0..100 {
            assert!(matches!(s.get(session(1), URL), PreviewState::Ready(_)));
        }
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    }

    /// Edge case (a): a session ends while its preview is being fetched.
    /// The late answer is dropped, nothing is kept for the ended session,
    /// and the next session fetches on its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_ending_mid_preview_leaves_nothing_for_the_next() {
        let fake = Fake::new(Ok(SitePreview {
            title: Some("late".into()),
            ..SitePreview::default()
        }));
        *fake.held.lock().unwrap() = true;
        let s = previews(&fake);
        let mut rx = s.subscribe();
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        while fake.in_flight.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.end_session(session(1));
        fake.release();
        tokio::time::timeout(Duration::from_secs(30), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            s.get(session(1), URL),
            PreviewState::Failed(Failure::Unavailable)
        );
        assert!(s.inner.lock().entries.is_empty(), "nothing kept");
        assert!(matches!(
            settled(&s, session(2), URL).await,
            PreviewState::Ready(_)
        ));
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reconnect_retries_network_failures_but_not_refusals() {
        let fake = Fake::new(Err(Failure::Unavailable));
        let s = previews(&fake);
        let blocked = "https://blocked.example/";
        assert_eq!(
            settled(&s, session(1), URL).await,
            PreviewState::Failed(Failure::Unavailable)
        );
        *fake.answer.lock().unwrap() = Err(Failure::BlockedDestination);
        assert_eq!(
            settled(&s, session(1), blocked).await,
            PreviewState::Failed(Failure::BlockedDestination)
        );
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2, "no refetch loop");
        *fake.answer.lock().unwrap() = Ok(SitePreview::default());
        s.retry_unavailable(session(1));
        assert!(matches!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(_)
        ));
        assert_eq!(
            s.get(session(1), blocked),
            PreviewState::Failed(Failure::BlockedDestination)
        );
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 3);
    }

    /// Taking the consent back drops the previews and the answer of a fetch
    /// still running; the same link asked for again gets a fetch of its own,
    /// which the cancelled one never settles.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn forgetting_all_drops_late_answers() {
        let page = |title: &str| SitePreview {
            title: Some(title.into()),
            ..SitePreview::default()
        };
        let fake = Fake::new(Ok(page("old")));
        *fake.held.lock().unwrap() = true;
        let s = previews(&fake);
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        while fake.in_flight.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.forget_all();
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        *fake.answer.lock().unwrap() = Ok(page("new"));
        fake.release();
        assert_eq!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(Arc::new(page("new")))
        );
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
    }

    /// A session's previews run one at a time, so a page that hangs holds
    /// one broker slot of the partition; the queued ones still arrive.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_runs_one_preview_at_a_time() {
        let fake = Fake::new(Ok(SitePreview::default()));
        *fake.held.lock().unwrap() = true;
        let s = previews(&fake);
        let urls: Vec<String> = (0..4)
            .map(|i| format!("https://slow.example.org/{i}"))
            .collect();
        for u in &urls {
            assert_eq!(s.get(session(1), u), PreviewState::Loading);
        }
        assert_eq!(s.get(session(2), URL), PreviewState::Loading);
        until_and_stays("one per session", Duration::from_millis(50), || {
            fake.fetches.load(Ordering::SeqCst) == 2
        })
        .await;
        fake.release();
        for u in &urls {
            assert!(matches!(
                settled(&s, session(1), u).await,
                PreviewState::Ready(_)
            ));
        }
        assert_eq!(fake.most_in_flight.load(Ordering::SeqCst), 2);
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 5);
    }

    /// A fetch that panics settles as unavailable instead of loading
    /// forever.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_panicking_fetch_settles_as_unavailable() {
        let fake = Fake::new(Ok(SitePreview::default()));
        let s = previews(&fake);
        assert_eq!(
            settled(&s, session(1), "https://panic.example.org/").await,
            PreviewState::Failed(Failure::Unavailable)
        );
        assert!(matches!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(_)
        ));
    }

    /// A full cache forgets the least recently drawn settled entry, never a
    /// fetch in flight.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_cache_forgets_the_least_recently_drawn() {
        let fake = Fake::new(Ok(SitePreview::default()));
        let s = SitePreviews::with_max(
            Arc::clone(&fake) as Arc<dyn MediaFetch>,
            tokio::runtime::Handle::current(),
            2,
        );
        let (a, b, c) = (
            "https://a.example.org/",
            "https://b.example.org/",
            "https://c.example.org/",
        );
        settled(&s, session(1), a).await;
        settled(&s, session(1), b).await;
        s.get(session(1), a);
        settled(&s, session(1), c).await;
        assert!(matches!(s.get(session(1), a), PreviewState::Ready(_)));
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 3, "a was kept");
        *fake.held.lock().unwrap() = true;
        assert_eq!(s.get(session(1), b), PreviewState::Loading, "b went");
        assert_eq!(s.get(session(1), URL), PreviewState::Loading);
        assert!(
            s.inner
                .lock()
                .entries
                .contains_key(&(session(1), Arc::from(b))),
            "a fetch in flight is never forgotten"
        );
        fake.release();
        assert!(matches!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(_)
        ));
    }

    /// Retry fetches a failed preview exactly once more, and changes
    /// nothing for an answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn retry_fetches_a_failed_preview_once_more() {
        let fake = Fake::new(Err(Failure::BlockedDestination));
        let s = previews(&fake);
        assert!(matches!(
            settled(&s, session(1), URL).await,
            PreviewState::Failed(_)
        ));
        *fake.answer.lock().unwrap() = Ok(SitePreview::default());
        s.retry(session(1), URL);
        assert!(matches!(
            settled(&s, session(1), URL).await,
            PreviewState::Ready(_)
        ));
        for _ in 0..10 {
            s.get(session(1), URL);
        }
        s.retry(session(1), URL);
        assert!(matches!(s.get(session(1), URL), PreviewState::Ready(_)));
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
    }
}
