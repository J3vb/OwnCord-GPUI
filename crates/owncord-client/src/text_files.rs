//! The start of attached text files, fetched once per (session, file) and
//! made ready to draw off the UI thread.

use std::sync::Arc;

use owncord_proto::SessionId;
use owncord_text::file_preview::preview_text;
use owncord_transport::{Failure, TransportError};
use tokio::sync::watch;

use crate::fetched::{Fetched, Fetches, Limits};
use crate::images::BoxFuture;

pub use owncord_text::file_preview::{
    COLLAPSED_LINES, Colored, FileType, MAX_BYTES, MAX_LINES, Preview, file_type,
};

/// Fetches the start of a file of a session's server.
pub trait TextFetch: Send + Sync {
    /// The first `max` bytes of the media route `path`.
    fn head(
        &self,
        session: SessionId,
        path: String,
        max: usize,
    ) -> BoxFuture<'_, Result<Vec<u8>, TransportError>>;
}

/// A fetched file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFile {
    /// It holds bytes that are no text.
    Binary,
    /// Its start.
    Text(Arc<Preview>),
}

/// A file's state for a view.
pub type TextFileState = Fetched<TextFile>;

/// Most files kept. Every row laid out asks again each frame, so this is well
/// above what fits on screen.
const MAX_ENTRIES: usize = 200;

/// Fetches one session runs at once.
const PER_SESSION: usize = 4;

/// The cache of text files. Cheap to clone.
#[derive(Clone)]
pub struct TextFiles {
    fetch: Arc<dyn TextFetch>,
    inner: Fetches<TextFile>,
}

impl std::fmt::Debug for TextFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextFiles").finish_non_exhaustive()
    }
}

impl TextFiles {
    /// A cache that fetches through `fetch` and spawns on `runtime`.
    pub fn new(fetch: Arc<dyn TextFetch>, runtime: tokio::runtime::Handle) -> Self {
        let limits = Limits {
            max_entries: MAX_ENTRIES,
            per_session: PER_SESSION,
        };
        Self {
            fetch,
            inner: Fetches::new(limits, runtime),
        }
    }

    /// Counts up each time a file arrived or failed.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.subscribe()
    }

    /// The file `id` of `size` bytes and type `file`; starts its fetch when
    /// it has none.
    pub fn get(&self, session: SessionId, id: &str, size: u64, file: FileType) -> TextFileState {
        self.inner.get(session, id, || {
            let fetch = Arc::clone(&self.fetch);
            let path = crate::downloads::file_path(id);
            async move {
                let path = path.map_err(|_| Failure::Unavailable)?;
                let data = fetch
                    .head(session, path, MAX_BYTES)
                    .await
                    .map_err(|_| Failure::Unavailable)?;
                Ok(match preview_text(&data, size, file.language) {
                    Some(preview) => TextFile::Text(Arc::new(preview)),
                    None => TextFile::Binary,
                })
            }
        })
    }

    /// Forgets `session`'s failed fetches, so they are tried again: call
    /// when the session reconnects.
    pub fn retry_unavailable(&self, session: SessionId) {
        self.inner.retry_unavailable(session);
    }

    /// Drops the files of `session` and cancels its fetches.
    pub fn end_session(&self, session: SessionId) {
        self.inner.end_session(session);
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::*;

    /// A fake server: counts fetches, and answers `answer` once `open` has a
    /// permit.
    struct Fake {
        answer: Mutex<Option<Vec<u8>>>,
        fetches: AtomicUsize,
        open: Semaphore,
    }

    impl Fake {
        fn new(answer: Option<&[u8]>, open: usize) -> Arc<Self> {
            Arc::new(Self {
                answer: Mutex::new(answer.map(<[u8]>::to_vec)),
                fetches: AtomicUsize::new(0),
                open: Semaphore::new(open),
            })
        }
    }

    impl TextFetch for Fake {
        fn head(
            &self,
            _: SessionId,
            path: String,
            max: usize,
        ) -> BoxFuture<'_, Result<Vec<u8>, TransportError>> {
            assert_eq!((path.as_str(), max), ("/api/v1/files/f1", MAX_BYTES));
            self.fetches.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let _open = self.open.acquire().await;
                self.answer
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or(TransportError::Closed)
            })
        }
    }

    fn files(fake: &Arc<Fake>) -> TextFiles {
        TextFiles::new(
            Arc::clone(fake) as Arc<dyn TextFetch>,
            tokio::runtime::Handle::current(),
        )
    }

    fn session(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    const PLAIN: FileType = FileType {
        name: "Text",
        language: None,
    };

    async fn settled(files: &TextFiles) -> TextFileState {
        let mut rx = files.subscribe();
        loop {
            match files.get(session(1), "f1", 3, PLAIN) {
                Fetched::Loading => {
                    tokio::time::timeout(Duration::from_secs(30), rx.changed())
                        .await
                        .unwrap()
                        .unwrap();
                }
                other => return other,
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_binary_file_is_asked_for_once() {
        let fake = Fake::new(Some(b"a\0b"), 1);
        let files = files(&fake);
        for _ in 0..2 {
            assert_eq!(settled(&files).await, Fetched::Ready(TextFile::Binary));
        }
        assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_fetch_is_tried_again_after_a_reconnect() {
        let fake = Fake::new(None, 1);
        let files = files(&fake);
        assert_eq!(settled(&files).await, Fetched::Failed(Failure::Unavailable));
        *fake.answer.lock().unwrap() = Some(b"hi\n".to_vec());
        assert_eq!(settled(&files).await, Fetched::Failed(Failure::Unavailable));
        files.retry_unavailable(session(1));
        let Fetched::Ready(TextFile::Text(preview)) = settled(&files).await else {
            panic!("no text");
        };
        assert_eq!(&*preview.full.text, "hi");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_arrives_after_its_session_ended_is_thrown_away() {
        let fake = Fake::new(Some(b"hi\n"), 0);
        let files = files(&fake);
        assert_eq!(files.get(session(1), "f1", 3, PLAIN), Fetched::Loading);
        files.end_session(session(1));
        fake.open.add_permits(1);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(files.inner.lock().entries.is_empty());
        assert_eq!(
            files.get(session(1), "f1", 3, PLAIN),
            Fetched::Failed(Failure::Unavailable)
        );
    }
}
