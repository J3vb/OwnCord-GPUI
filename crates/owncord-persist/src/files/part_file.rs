//! A file the user saves (a download), written in pieces: a temp file next
//! to the chosen path, renamed over it only once every piece is on disk, so
//! a download that fails part way leaves the folder as it was. A note about
//! each one lets the next start remove what a crash left ([`track_in`]).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tempfile::NamedTempFile;

use crate::error::{PersistError, io_err};

const PREFIX: &str = ".owncord-";
const SUFFIX: &str = ".part";

/// Most notes read at a start, and the longest one.
const MAX_NOTES: usize = 256;
const MAX_NOTE_BYTES: u64 = 32 * 1024;

/// Where this process keeps a note about each download under way.
static NOTES: OnceLock<PathBuf> = OnceLock::new();

/// Whether `path` is named as a part file.
#[must_use]
pub fn is_part_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(SUFFIX))
}

/// From now on `notes` holds a note about each download of this process.
/// Returns the part files an earlier process left behind: give each to
/// [`LeftPart::remove`]. Call it once, before the first download. Blocking.
#[must_use]
pub fn track_in(notes: PathBuf) -> Vec<LeftPart> {
    let left = left_in(&notes);
    // A second call in one process (tests) leaves the first folder.
    let _ = NOTES.set(notes);
    left
}

fn left_in(notes: &Path) -> Vec<LeftPart> {
    let Ok(entries) = std::fs::read_dir(notes) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(MAX_NOTES)
        .map(|e| LeftPart {
            part: crate::atomic::read_capped(&e.path(), MAX_NOTE_BYTES)
                .ok()
                .flatten()
                .and_then(|text| String::from_utf8(text).ok())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && is_part_file(p)),
            _note: Note(e.path()),
        })
        .collect()
}

/// A download that a crash or a power cut ended.
#[derive(Debug)]
pub struct LeftPart {
    /// What was written; `None` when the note does not name a part file.
    part: Option<PathBuf>,
    _note: Note,
}

impl LeftPart {
    /// Deletes what was written, and the note. Blocking: the folder may be
    /// on another computer.
    pub fn remove(self) {
        let Some(part) = &self.part else {
            return;
        };
        // Only a file: whatever else has the name now is not ours.
        if std::fs::symlink_metadata(part).is_ok_and(|m| m.is_file())
            && let Err(e) = std::fs::remove_file(part)
        {
            tracing::warn!(error = %e, "a broken-off download was not removed");
        }
    }
}

/// The note about one part file; it goes with the download.
#[derive(Debug)]
struct Note(PathBuf);

impl Note {
    /// Notes `part` down in `notes`; a download goes on without a note.
    fn take(notes: &Path, part: &Path) -> Option<Self> {
        let part = std::path::absolute(part).ok()?;
        let (name, text) = (part.file_name()?, part.to_str()?);
        let note = Self(notes.join(name));
        crate::paths::ensure_dir(notes).ok()?;
        crate::atomic::write_atomic(&note.0, text.as_bytes()).ok()?;
        Some(note)
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        // Left behind, it only names a file that is gone.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A partly written file; dropping it without [`PartFile::commit`] deletes
/// what was written.
#[derive(Debug)]
pub struct PartFile {
    // Before the note: the file goes first.
    temp: NamedTempFile,
    target: PathBuf,
    written: u64,
    _note: Option<Note>,
}

impl PartFile {
    /// Starts a file that will become `target`. Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] when the folder cannot take a new file.
    pub fn create(target: &Path) -> Result<Self, PersistError> {
        Self::create_noted(target, NOTES.get().map(PathBuf::as_path))
    }

    fn create_noted(target: &Path, notes: Option<&Path>) -> Result<Self, PersistError> {
        let dir = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let temp = tempfile::Builder::new()
            // Short and fixed, so any name the folder takes fits once the
            // random part and the suffix are added.
            .prefix(PREFIX)
            .suffix(SUFFIX)
            .tempfile_in(dir)
            .map_err(io_err(target))?;
        let note = notes.and_then(|notes| Note::take(notes, temp.path()));
        Ok(Self {
            temp,
            target: target.to_path_buf(),
            written: 0,
            _note: note,
        })
    }

    /// Appends `bytes`. Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`], for example a full disk.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), PersistError> {
        self.temp.write_all(bytes).map_err(io_err(&self.target))?;
        self.written = self
            .written
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        Ok(())
    }

    /// Bytes written so far.
    #[must_use]
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Syncs the file, marks it as downloaded (Windows) and renames it over
    /// the target (replacing a file the user chose to overwrite). Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`]; the partial file is removed on failure.
    pub fn commit(self) -> Result<(), PersistError> {
        let target = self.target;
        self.temp.as_file().sync_all().map_err(io_err(&target))?;
        // A folder that cannot keep the mark still takes the file.
        if let Err(e) = owncord_platform::mark_downloaded(self.temp.path()) {
            tracing::debug!(error = %e, "the download mark was not written");
        }
        self.temp
            .persist(&target)
            .map_err(|e| io_err(&target)(e.error))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oc-part-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entries(d: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn pieces_become_the_file_only_on_commit() {
        let d = dir("commit");
        let target = d.join("notes.pdf");
        std::fs::write(&target, b"old").unwrap();
        let mut part = PartFile::create(&target).unwrap();
        part.write(b"new ").unwrap();
        part.write(b"bytes").unwrap();
        assert_eq!(part.written(), 9);
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "untouched so far");
        part.commit().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new bytes");
        assert_eq!(entries(&d), ["notes.pdf"]);
        #[cfg(windows)]
        assert_eq!(
            std::fs::read_to_string(d.join("notes.pdf:Zone.Identifier")).unwrap(),
            "[ZoneTransfer]\r\nZoneId=3\r\n"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_as_long_as_the_folder_takes_still_saves() {
        let d = dir("long");
        // 255 bytes, the most a name can take; on Windows the whole path
        // must also stay under 260 characters (G-444).
        let room = if cfg!(windows) {
            255.min(250usize.saturating_sub(d.as_os_str().len()))
        } else {
            255
        };
        let target = d.join(format!("{}.zip", "a".repeat(room.saturating_sub(4))));
        let mut part = PartFile::create(&target).unwrap();
        part.write(b"x").unwrap();
        part.commit().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A download that a crash ended goes at the next start; one that ended
    /// in the usual way has nothing left to remove.
    #[test]
    fn a_broken_off_download_goes_at_the_next_start() {
        let d = dir("crash");
        let (notes, saved) = (d.join("notes"), d.join("saved"));
        std::fs::create_dir_all(&saved).unwrap();
        let start = |name: &str| PartFile::create_noted(&saved.join(name), Some(&notes)).unwrap();
        start("whole.zip").commit().unwrap();
        drop(start("cancelled.zip"));
        assert!(entries(&notes).is_empty());

        let mut crashed = start("video.mp4");
        crashed.write(b"half").unwrap();
        std::mem::forget(crashed);
        assert_eq!(entries(&saved).len(), 2);
        // A note that names anything else deletes nothing.
        let other = saved.join("whole.zip");
        std::fs::write(notes.join("odd"), other.to_str().unwrap()).unwrap();
        left_in(&notes).into_iter().for_each(LeftPart::remove);
        assert_eq!(entries(&saved), ["whole.zip"]);
        assert!(entries(&notes).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_dropped_download_leaves_nothing() {
        let d = dir("drop");
        let mut part = PartFile::create(&d.join("clip.mp4")).unwrap();
        part.write(b"half").unwrap();
        drop(part);
        assert!(entries(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
