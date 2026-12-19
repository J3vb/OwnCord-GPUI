//! Saving an attachment the user asked for (UI-19's download button): the
//! file streams from the server into a part file next to the path the user
//! picked, and replaces it only once every byte is on disk, so a download
//! that fails part way leaves the folder as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use owncord_persist::PartFile;
use owncord_proto::SessionId;
use owncord_transport::{MediaDownload, TransportError};

use crate::images::{BoxFuture, ImageSource};

pub use owncord_persist::downloads_dir;
pub use owncord_text::file_name::clean_file_name;

/// The most one download writes (a server cannot fill a disk past it).
pub const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Bytes gathered before a write to disk.
const WRITE_BATCH: usize = 1024 * 1024;

/// Why a download did not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    /// The session ended, or never had a server connection.
    #[error("no live session")]
    NoSession,
    /// The attachment id cannot name a file route.
    #[error("not a file")]
    NotAFile,
    /// The server or the network failed (the server's status, if any).
    #[error("the download failed")]
    Network(Option<u16>),
    /// The file is larger than [`MAX_DOWNLOAD_BYTES`].
    #[error("the file is too large")]
    TooLarge,
    /// The file could not be written (a full disk, no permission).
    #[error("the file could not be written")]
    Disk,
}

impl From<TransportError> for SaveError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Http { status, .. } => Self::Network(Some(status)),
            TransportError::BodyTooLarge { .. } => Self::TooLarge,
            TransportError::Closed => Self::NoSession,
            _ => Self::Network(None),
        }
    }
}

/// The save seam: the client downloads with the session's transport and
/// bearer.
pub trait FileSaver: Send + Sync + 'static {
    /// Saves attachment `id` of `session` to `dest`, adding each written
    /// byte to `progress`. Returns the bytes saved.
    fn save(
        &self,
        session: SessionId,
        id: String,
        dest: PathBuf,
        progress: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<u64, SaveError>>;
}

/// A body read in pieces.
pub trait Pieces: Send {
    /// The next piece, or `None` at the end.
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, TransportError>>;
}

impl Pieces for MediaDownload {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, TransportError>> {
        Box::pin(self.chunk())
    }
}

/// The server path of attachment `id`.
///
/// # Errors
///
/// [`SaveError::NotAFile`] for an id that cannot name a file.
pub fn file_path(id: &str) -> Result<String, SaveError> {
    ImageSource::attachment(id, false)
        .map(|s| s.path())
        .ok_or(SaveError::NotAFile)
}

/// Writes `pieces` to `dest` through a part file, adding what is written to
/// `progress`. On any failure the part file is removed and `dest` is left
/// as it was.
///
/// # Errors
///
/// [`SaveError::Network`] or [`SaveError::TooLarge`] from the body,
/// [`SaveError::Disk`] from the folder.
pub async fn write_pieces(
    pieces: &mut dyn Pieces,
    dest: &Path,
    progress: &AtomicU64,
) -> Result<u64, SaveError> {
    let target = dest.to_path_buf();
    let mut part = blocking(move || PartFile::create(&target)).await?;
    let mut batch = Vec::with_capacity(WRITE_BATCH);
    loop {
        let piece = pieces.next().await?;
        let done = piece.is_none();
        if let Some(p) = piece {
            batch.extend_from_slice(&p);
        }
        if batch.len() >= WRITE_BATCH || (done && !batch.is_empty()) {
            let bytes = std::mem::take(&mut batch);
            let n = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            part = blocking(move || part.write(&bytes).map(|()| part)).await?;
            progress.fetch_add(n, Ordering::Relaxed);
        }
        if done {
            break;
        }
    }
    let total = part.written();
    blocking(move || part.commit()).await?;
    Ok(total)
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, owncord_persist::PersistError> + Send + 'static,
) -> Result<T, SaveError> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|_| SaveError::Disk)?
        .map_err(|e| {
            tracing::warn!(error = %e, "saving a download failed");
            SaveError::Disk
        })
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    struct Fake(Vec<Result<Vec<u8>, TransportError>>);

    impl Pieces for Fake {
        fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, TransportError>> {
            let next = if self.0.is_empty() {
                Ok(None)
            } else {
                self.0.remove(0).map(Some)
            };
            Box::pin(async move { next })
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oc-dl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn the_file_appears_whole() {
        let d = dir("whole");
        let dest = d.join("backup.zip");
        let big = vec![1u8; WRITE_BATCH + 10];
        let mut body = Fake(vec![Ok(big.clone()), Ok(b"end".to_vec())]);
        let progress = AtomicU64::new(0);
        let n = write_pieces(&mut body, &dest, &progress).await.unwrap();
        let mut want = big;
        want.extend_from_slice(b"end");
        assert_eq!(n, u64::try_from(want.len()).unwrap());
        assert_eq!(progress.load(Ordering::Relaxed), n);
        assert_eq!(std::fs::read(&dest).unwrap(), want);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Edge case: the network drops part way. The file the user may be
    /// replacing stays, and no part file is left behind.
    #[tokio::test]
    async fn a_download_cut_off_part_way_leaves_the_folder_as_it_was() {
        let d = dir("cut");
        let dest = d.join("notes.pdf");
        std::fs::write(&dest, b"old").unwrap();
        let mut body = Fake(vec![
            Ok(vec![2u8; WRITE_BATCH + 1]),
            Err(TransportError::Timeout(owncord_transport::Phase::Body)),
        ]);
        let err = write_pieces(&mut body, &dest, &AtomicU64::new(0))
            .await
            .unwrap_err();
        assert_eq!(err, SaveError::Network(None));
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_file_ids_name_a_path() {
        assert_eq!(file_path("ab-1").unwrap(), "/api/v1/files/ab-1");
        assert_eq!(file_path("../x"), Err(SaveError::NotAFile));
        assert_eq!(file_path(""), Err(SaveError::NotAFile));
    }
}
