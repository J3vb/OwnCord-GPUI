//! `SitePreviews`: previews of pages on other sites, fetched through the
//! external-content broker in the session's partition (UI-20, D-211), so a
//! message row asks once per (session, URL) however often it is drawn.
//!
//! - One fetch per key; its answer, an empty one included, or its failure
//!   stays until the session ends, so a page without metadata is never
//!   fetched again on the next frame. A failure is tried again by
//!   [`SitePreviews::retry`] (the card's Retry), and a network failure also
//!   after a reconnect ([`SitePreviews::retry_unavailable`]).
//! - Ending a session drops its entries and cancels its fetches; a fetch
//!   that finishes after that is thrown away.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_proto::SessionId;
use owncord_transport::Failure;
use tokio::sync::watch;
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

/// Most entries kept; past it the settled ones are forgotten (and fetched
/// again, mostly from the broker's own cache, when drawn).
const MAX_ENTRIES: usize = 4096;

type Key = (SessionId, Arc<str>);

#[derive(Default)]
struct State {
    entries: HashMap<Key, PreviewState>,
    sessions: HashMap<SessionId, CancellationToken>,
    ended: HashSet<SessionId>,
}

struct Inner {
    fetch: Arc<dyn MediaFetch>,
    state: Mutex<State>,
    ready: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tick(&self) {
        self.ready.send_modify(|n| *n = n.wrapping_add(1));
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
        Self {
            inner: Arc::new(Inner {
                fetch,
                state: Mutex::new(State::default()),
                ready: watch::channel(0).0,
                runtime,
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
        let url: Arc<str> = Arc::from(url);
        let key = (session, url);
        if let Some(found) = st.entries.get(&key) {
            return found.clone();
        }
        if st.ended.contains(&session) {
            return PreviewState::Failed(Failure::Unavailable);
        }
        if st.entries.len() >= MAX_ENTRIES {
            st.entries.retain(|_, e| matches!(e, PreviewState::Loading));
        }
        st.entries.insert(key.clone(), PreviewState::Loading);
        let cancel = st.sessions.entry(session).or_default().clone();
        drop(st);
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let outcome = tokio::select! {
                () = cancel.cancelled() => None,
                r = inner.fetch.preview(session, Arc::clone(&key.1)) => Some(r),
            };
            let mut st = inner.lock();
            if !st.ended.contains(&session) {
                let state = match outcome {
                    Some(Ok(p)) => PreviewState::Ready(Arc::new(p)),
                    Some(Err(f)) => PreviewState::Failed(f),
                    None => PreviewState::Failed(Failure::Unavailable),
                };
                st.entries.insert(key, state);
            }
            drop(st);
            inner.tick();
        });
        PreviewState::Loading
    }

    /// Forgets the failure of `url` for `session`, so the next
    /// [`get`](Self::get) fetches it once more; an answer or a fetch in
    /// flight stays.
    pub fn retry(&self, session: SessionId, url: &str) {
        let key = (session, Arc::from(url));
        let mut st = self.inner.lock();
        if matches!(st.entries.get(&key), Some(PreviewState::Failed(_))) {
            st.entries.remove(&key);
        }
        drop(st);
        self.inner.tick();
    }

    /// Forgets `session`'s network failures, so their previews are fetched
    /// again: call when the session reconnects.
    pub fn retry_unavailable(&self, session: SessionId) {
        self.inner.lock().entries.retain(|(s, _), e| {
            *s != session
                || !matches!(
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
        st.ended.insert(session);
        if let Some(cancel) = st.sessions.remove(&session) {
            cancel.cancel();
        }
        st.entries.retain(|(s, _), _| *s != session);
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::Notify;

    use super::super::store::BoxFuture;
    use super::*;

    /// A fake broker: counts fetches, answers `answer`, and holds each
    /// fetch until released when `held`.
    struct Fake {
        answer: Mutex<Result<SitePreview, Failure>>,
        fetches: AtomicUsize,
        held: Mutex<bool>,
        gate: Notify,
    }

    impl Fake {
        fn new(answer: Result<SitePreview, Failure>) -> Arc<Self> {
            Arc::new(Self {
                answer: Mutex::new(answer),
                fetches: AtomicUsize::new(0),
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
            _: Arc<str>,
        ) -> BoxFuture<'_, Result<SitePreview, Failure>> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                loop {
                    let wait = self.gate.notified();
                    if !*self.held.lock().unwrap() {
                        break;
                    }
                    wait.await;
                }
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
                    tokio::time::timeout(Duration::from_secs(5), rx.changed())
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
        s.end_session(session(1));
        fake.release();
        tokio::time::timeout(Duration::from_secs(5), rx.changed())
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
