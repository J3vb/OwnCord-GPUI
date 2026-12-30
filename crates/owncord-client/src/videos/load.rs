//! Fetching a video's file in parts, as [`VideoFile`] asks for them.

use std::ops::Range;
use std::sync::{Arc, Weak};
use std::time::Duration;

use owncord_transport::{MediaPart, TransportError};

use super::file::{RUN, VideoFile};
use super::{Poster, Showing, Video, VideoError};
use crate::images::store::BoxFuture;
use crate::types::SessionId;

/// The largest file that plays in the app: more than a server lets people
/// upload unless its owner raised that.
pub const MAX_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;

/// The first part: enough for the first picture of most videos.
const FIRST: u64 = 256 * 1024;

/// How often a part is asked for again, and how long after the first time.
const TRIES: u32 = 4;
const AGAIN: Duration = Duration::from_millis(500);

/// The fetch seam: a part of attachment `id` of `session`, as an automatic
/// video load. A server that only gives whole files gives that, when it is at
/// most `whole` bytes.
pub trait PartFetch: Send + Sync {
    /// Fetches the bytes in `range`, or fewer at the end of the file.
    fn fetch_part(
        &self,
        session: SessionId,
        id: String,
        range: Range<u64>,
        whole: u64,
    ) -> BoxFuture<'static, Result<MediaPart, TransportError>>;
}

/// What is loaded, and how much of it beforehand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// Only what the first picture needs.
    Poster,
    /// What plays next, and some megabytes after it.
    Play,
}

impl Load {
    fn ahead(self) -> u64 {
        match self {
            Self::Poster => 0,
            Self::Play => 16 * 1024 * 1024,
        }
    }

    /// The most bytes taken of a file.
    fn most(self) -> u64 {
        match self {
            Self::Poster => 64 * 1024 * 1024,
            // Watched more than once it may be fetched more than once.
            Self::Play => u64::MAX,
        }
    }

    /// The largest file taken from a server that gives it only whole.
    fn whole(self) -> u64 {
        match self {
            Self::Poster => 4 * 1024 * 1024,
            Self::Play => 128 * 1024 * 1024,
        }
    }
}

/// Starts loading attachment `id` of `session`. The file is there once its
/// first part is; the rest follows as it is read, until the last reader lets
/// go of the file or stops it.
pub async fn start_load(
    fetch: Arc<dyn PartFetch>,
    session: SessionId,
    id: String,
    load: Load,
) -> Result<Arc<VideoFile>, VideoError> {
    let part = fetched(&*fetch, session, &id, 0..FIRST, load).await?;
    if part.total == 0 || part.total > MAX_VIDEO_BYTES {
        return Err(VideoError::Unsupported);
    }
    let file = Arc::new(VideoFile::new(part.total, load.ahead()));
    file.put(part.start, &part.bytes);
    let loader = Loader(Arc::downgrade(&file));
    // detached: ends when the file is let go or stopped; a panic stops it.
    tokio::spawn(async move {
        // What nothing waits for yet did not come: it is asked for again once
        // something does.
        let mut failed = false;
        let mut taken = 0;
        loop {
            let Some(file) = loader.0.upgrade().filter(|file| file.end().is_none()) else {
                return;
            };
            let rests = failed && !file.needs(&(0..file.len()));
            let Some(range) = file.wanted().filter(|_| !rests) else {
                // Looked at again now and then: it may be gone.
                let asked = file.asked();
                drop(tokio::time::timeout(Duration::from_secs(2), asked).await);
                continue;
            };
            let part = fetched(&*fetch, session, &id, range.clone(), load);
            tokio::select! {
                part = part => {
                    failed = !part.is_ok_and(|part| {
                        part.total == file.len() && file.put(part.start, &part.bytes)
                    });
                    if failed && file.needs(&range) {
                        file.stop(VideoError::Fetch);
                    }
                    taken += range.end - range.start;
                    if taken > load.most() {
                        file.stop(VideoError::Unsupported);
                    }
                }
                () = elsewhere(&file, &range) => {}
            }
        }
    });
    Ok(file)
}

/// The poster of attachment `id` of `session`, about as large as `fit` pixels.
/// Only the parts of the file it needs are loaded; dropping this ends that.
pub async fn load_poster(
    fetch: Arc<dyn PartFetch>,
    session: SessionId,
    id: String,
    fit: (u32, u32),
) -> Result<Poster, VideoError> {
    let file = start_load(fetch, session, id, Load::Poster).await?;
    let _loading = Loading(Some(Arc::clone(&file)));
    let work = tokio::task::spawn_blocking(move || Video::poster(file, fit));
    work.await.map_err(|_| VideoError::Corrupt)?
}

/// Attachment `id` of `session`, ready to play, its pictures about as large
/// as `fit` pixels at first. Dropping this ends the load.
pub async fn load_showing(
    fetch: Arc<dyn PartFetch>,
    session: SessionId,
    id: String,
    fit: (u32, u32),
) -> Result<Showing, VideoError> {
    let file = start_load(fetch, session, id, Load::Play).await?;
    let mut loading = Loading(Some(Arc::clone(&file)));
    let work = tokio::task::spawn_blocking(move || Showing::new(file, fit));
    let showing = work.await.map_err(|_| VideoError::Corrupt)??;
    // The one who plays it stops it from now on.
    loading.0 = None;
    Ok(showing)
}

/// A file that nobody else stops: whoever reads it waits no longer once this
/// is dropped.
struct Loading(Option<Arc<VideoFile>>);

impl Drop for Loading {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            file.stop(VideoError::Stopped);
        }
    }
}

/// Stops the file when its loading ends, so no reader waits for nothing.
struct Loader(Weak<VideoFile>);

impl Drop for Loader {
    fn drop(&mut self) {
        if let Some(file) = self.0.upgrade() {
            file.stop(VideoError::Fetch);
        }
    }
}

/// Resolves when what is read is no longer in `range`, or nothing is.
async fn elsewhere(file: &VideoFile, range: &Range<u64>) {
    while !file.left(range) && file.end().is_none() {
        file.asked().await;
    }
}

async fn fetched(
    fetch: &dyn PartFetch,
    session: SessionId,
    id: &str,
    range: Range<u64>,
    load: Load,
) -> Result<MediaPart, VideoError> {
    debug_assert!(range.end - range.start <= RUN.max(FIRST));
    let mut wait = AGAIN;
    for _ in 1..TRIES {
        let part = fetch.fetch_part(session, id.to_owned(), range.clone(), load.whole());
        match part.await {
            Ok(part) => return Ok(part),
            // What the server refuses it refuses again, unless it is busy.
            Err(TransportError::Http { status, .. }) if status < 500 && status != 429 => {
                return Err(VideoError::Fetch);
            }
            Err(TransportError::BodyTooLarge { .. } | TransportError::ForeignOrigin) => {
                return Err(VideoError::Fetch);
            }
            Err(_) => tokio::time::sleep(wait).await,
        }
        wait *= 2;
    }
    let part = fetch.fetch_part(session, id.to_owned(), range, load.whole());
    part.await.map_err(|_| VideoError::Fetch)
}
