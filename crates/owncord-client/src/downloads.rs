//! Saving an attachment the user asked for (UI-19's download button): the
//! file streams from the server into a part file next to the path the user
//! picked, and replaces it only once every byte is on disk, so a download
//! that fails part way leaves the folder as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use owncord_persist::{PartFile, is_part_file};
use owncord_proto::SessionId;
use owncord_transport::{MediaDownload, TransportError};

use crate::images::{BoxFuture, ImageFormat, ImageSource, sniff};

pub use owncord_persist::downloads_dir;
pub use owncord_text::file_name::clean_file_name;
pub use progress::Progress;

mod progress;

/// The name of a message's file as its card, the viewer and the save window
/// show it: cleaned, without its spoiler mark.
pub fn shown_file_name(name: &str) -> String {
    clean_file_name(crate::uploads::plain_name(name))
}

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
    /// The user stopped it.
    #[error("the download was stopped")]
    Stopped,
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
        progress: Arc<Progress>,
    ) -> BoxFuture<'static, Result<u64, SaveError>>;

    /// Where files of `session` opened in another app are kept: a folder in
    /// the account's cache, removed with the account. `None` when the
    /// session has no account folder.
    fn open_dir(&self, _session: SessionId) -> Option<PathBuf> {
        None
    }
}

/// Files kept in an account's open folder; older ones are removed when
/// another is opened.
pub const OPEN_KEEP: usize = 3;

/// Where attachment `id` named `name` goes in an open folder: the id keeps
/// two files of the same name apart.
pub fn open_path(dir: &Path, id: &str, name: &str) -> PathBuf {
    let id: String = id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(40)
        .collect();
    // Cleaned before the id goes in front: cleaning drops anything up to
    // a path separator, which would take the id with it.
    dir.join(clean_file_name(&format!("{id}-{}", clean_file_name(name))))
}

/// The job behind opening attachment `id` of `session` from `dir`: when
/// `dest` already holds all `size` bytes it is used as it is, else the
/// folder is readied and the file downloaded there.
pub fn fetch_for_opening(
    saver: Arc<dyn FileSaver>,
    session: SessionId,
    id: String,
    dir: PathBuf,
    dest: PathBuf,
    size: u64,
    progress: Arc<Progress>,
) -> BoxFuture<'static, Result<u64, SaveError>> {
    Box::pin(async move {
        let probe = dest.clone();
        let whole = tokio::task::spawn_blocking(move || {
            std::fs::metadata(&probe).is_ok_and(|m| m.is_file() && m.len() == size)
        })
        .await
        .unwrap_or(false);
        if whole {
            progress.add(size);
            return Ok(size);
        }
        ready_open_dir(dir, dest.clone()).await?;
        saver.save(session, id, dest, progress).await
    })
}

/// A part file older than this is left from a download that ended badly.
const PART_STALE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Readies `dir` for `next`: creates it, then removes all but the newest
/// [`OPEN_KEEP`] - 1 other files (a file another app still holds open
/// stays). Runs the file work on a blocking thread.
pub async fn ready_open_dir(dir: PathBuf, next: PathBuf) -> Result<(), SaveError> {
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|_| SaveError::Disk)?;
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
            .map_err(|_| SaveError::Disk)?
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| *p != next)
            .filter_map(|p| {
                let at = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
                Some((at, p))
            })
            // A part file still being written belongs to a download that
            // runs; one left by a crash goes once it is an hour old.
            .filter(|(at, p)| !is_part_file(p) || at.elapsed().is_ok_and(|age| age >= PART_STALE))
            .collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, old) in files.into_iter().skip(OPEN_KEEP.saturating_sub(1)) {
            // Still open elsewhere (Windows): it goes next time.
            drop(std::fs::remove_file(old));
        }
        Ok(())
    })
    .await
    .map_err(|_| SaveError::Disk)?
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

/// The job that writes `bytes` to `dest` through a part file, adding what is
/// written to `progress`.
pub fn save_bytes(
    bytes: Arc<Vec<u8>>,
    dest: PathBuf,
    progress: Arc<Progress>,
) -> BoxFuture<'static, Result<u64, SaveError>> {
    struct Once(Option<Arc<Vec<u8>>>);
    impl Pieces for Once {
        fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, TransportError>> {
            let next = self.0.take().map(|b| b.to_vec());
            Box::pin(async move { Ok(next) })
        }
    }
    Box::pin(async move { write_pieces(&mut Once(Some(bytes)), &dest, &progress).await })
}

/// The name to save the picture `bytes` under: `name`, cleaned, when it ends
/// like a picture's, else "image" and the ending of what the bytes are.
pub fn image_file_name(name: &str, bytes: &[u8]) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let known = ["gif", "png", "jpg", "jpeg", "webp", "avif", "bmp"];
    if ext.is_some_and(|e| known.contains(&e.as_str())) {
        return clean_file_name(name);
    }
    let ext = match sniff(bytes) {
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::Gif) => "gif",
        Some(ImageFormat::Webp) => "webp",
        Some(ImageFormat::Png) | None => "png",
    };
    format!("image.{ext}")
}

/// Where to save a file the user named `dest` in a save window that offered
/// `offered`: with the offered name's ending when the user typed none, so the
/// file still opens in its program. A file already there under that longer
/// name is not replaced, because the window did not ask about it.
pub fn with_offered_ending(dest: PathBuf, offered: &str) -> PathBuf {
    let Some(ending) = Path::new(offered).extension() else {
        return dest;
    };
    if dest.extension().is_some() {
        return dest;
    }
    let longer = dest.with_extension(ending);
    if longer.symlink_metadata().is_ok() {
        dest
    } else {
        longer
    }
}

/// The server path of attachment `id`.
///
/// # Errors
///
/// [`SaveError::NotAFile`] for an id that cannot name a file.
pub fn file_path(id: &str) -> Result<String, SaveError> {
    ImageSource::attachment(id, false)
        .and_then(|s| s.path())
        .ok_or(SaveError::NotAFile)
}

/// Writes `pieces` to `dest` through a part file, adding what is written to
/// `progress`. On any failure the part file is removed and `dest` is left
/// as it was.
///
/// # Errors
///
/// [`SaveError::Network`] or [`SaveError::TooLarge`] from the body,
/// [`SaveError::Disk`] from the folder, [`SaveError::Stopped`] when
/// `progress` was stopped before the file was put in its place.
pub async fn write_pieces(
    pieces: &mut dyn Pieces,
    dest: &Path,
    progress: &Progress,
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
            progress.add(n);
        }
        if done {
            break;
        }
    }
    let total = part.written();
    // The slow part of putting it in place, while it can still be stopped.
    part = blocking(move || part.sync().map(|()| part)).await?;
    if !progress.finish() {
        return Err(SaveError::Stopped);
    }
    blocking(move || part.commit()).await?;
    Ok(total)
}

/// File types a viewer only shows: pictures, video, sound, PDF and text.
const SHOWN: &[&str] = &[
    "aac", "bmp", "flac", "gif", "jpeg", "jpg", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "oga",
    "ogg", "opus", "pdf", "png", "txt", "wav", "webm", "webp",
];

/// Whether the file at `path` is one the app offers to open. Any other kind,
/// also one without an ending, the user opens from its folder.
#[must_use]
pub fn offered_to_open(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SHOWN.iter().any(|s| ext.eq_ignore_ascii_case(s)))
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
#[expect(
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

    #[test]
    fn only_a_file_a_viewer_shows_is_offered_to_open() {
        for other in [
            "setup.EXE",
            "x.ps1",
            "tool.AppImage",
            "noending",
            "a.pdf.lnk",
            "page.html",
            "logo.svg",
            "sheet.xlsm",
            "new.kind-of-file",
        ] {
            assert!(!offered_to_open(std::path::Path::new(other)), "{other}");
        }
        for shown in ["report.pdf", "photo.JPG", "notes.txt", "clip.mp4"] {
            assert!(offered_to_open(std::path::Path::new(shown)), "{shown}");
        }
    }

    #[tokio::test]
    async fn a_stopped_download_leaves_the_folder_as_it_was() {
        let d = dir("stopped");
        let dest = d.join("kept.txt");
        std::fs::write(&dest, b"old").unwrap();
        let progress = Progress::default();
        assert!(progress.stop());
        let mut body = Fake(vec![Ok(b"new".to_vec())]);
        let done = write_pieces(&mut body, &dest, &progress).await;
        assert_eq!(done, Err(SaveError::Stopped));
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn the_open_folder_keeps_the_newest_few() {
        let d = dir("open").join("videos");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".owncord-abc123.part"), b"x").unwrap();
        for n in 0..5 {
            std::fs::write(d.join(format!("f{n}")), b"x").unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + n);
            std::fs::File::options()
                .write(true)
                .open(d.join(format!("f{n}")))
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        ready_open_dir(d.clone(), d.join("f0")).await.unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [".owncord-abc123.part", "f0", "f3", "f4"],
            "the next file, the newest others and a download still running"
        );
        let fresh = d.join("new");
        ready_open_dir(d.join("sub"), fresh).await.unwrap();
        assert!(d.join("sub").is_dir(), "a missing folder is made");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn open_paths_keep_the_id_and_a_clean_name() {
        let p = open_path(Path::new("v"), "f/1:x", "clip.mp4");
        assert_eq!(p, Path::new("v").join("f1x-clip.mp4"));
        let p = open_path(Path::new("v"), "a1", "folder/clip.mp4");
        assert_eq!(
            p,
            Path::new("v").join("a1-clip.mp4"),
            "a folder in the name keeps the id"
        );
        let long = format!("{}.mp4", "n".repeat(400));
        let p = open_path(Path::new("v"), "a1", &long);
        let name = p.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("a1-") && name.ends_with(".mp4") && name.len() <= 240);
    }

    #[test]
    fn a_name_typed_without_an_ending_gets_the_offered_one() {
        let d = dir("ending");
        let holiday = d.join("holiday");
        let to = |dest: &Path, offered| with_offered_ending(dest.to_owned(), offered);
        assert_eq!(to(&holiday, "IMG_1.jpg"), d.join("holiday.jpg"));
        assert_eq!(to(&d.join("a.png"), "IMG_1.jpg"), d.join("a.png"));
        assert_eq!(to(&holiday, "README"), holiday);
        // Nobody was asked about replacing this one.
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("holiday.jpg"), b"mine").unwrap();
        assert_eq!(to(&holiday, "IMG_1.jpg"), holiday);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_picture_from_another_site_is_saved_with_an_ending() {
        let d = dir("bytes");
        let jpeg = Arc::new(vec![0xFF, 0xD8, 0xFF, 0xE0]);
        assert_eq!(image_file_name("cat.PNG", &jpeg), "cat.PNG");
        assert_eq!(image_file_name("view.php", &jpeg), "image.jpg");
        assert_eq!(image_file_name("i.example.net", b"?"), "image.png");
        let dest = d.join("cat.jpg");
        let done = Arc::<Progress>::default();
        let n = save_bytes(Arc::clone(&jpeg), dest.clone(), Arc::clone(&done)).await;
        assert_eq!((n.unwrap(), done.done()), (4, 4));
        assert_eq!(std::fs::read(&dest).unwrap(), *jpeg);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn the_file_appears_whole() {
        let d = dir("whole");
        let dest = d.join("backup.zip");
        let big = vec![1u8; WRITE_BATCH + 10];
        let mut body = Fake(vec![Ok(big.clone()), Ok(b"end".to_vec())]);
        let progress = Progress::default();
        let n = write_pieces(&mut body, &dest, &progress).await.unwrap();
        let mut want = big;
        want.extend_from_slice(b"end");
        assert_eq!(n, u64::try_from(want.len()).unwrap());
        assert_eq!(progress.done(), n);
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
        let err = write_pieces(&mut body, &dest, &Progress::default())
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
