//! A file the user saves (a download), written in pieces: a temp file next
//! to the chosen path, renamed over it only once every piece is on disk, so
//! a download that fails part way leaves the folder as it was.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use crate::error::PersistError;
use crate::files::clean_up::{PART_PREFIX, PART_SUFFIX, PartNote};

/// What errors call the file. Its own name is the user's, or somebody
/// else's, and errors go into the log.
const NAME: &str = "a saved file";

fn io_err(source: io::Error) -> PersistError {
    crate::error::io_err(Path::new(NAME))(source)
}

/// A partly written file; dropping it without [`PartFile::commit`] deletes
/// what was written.
#[derive(Debug)]
pub struct PartFile {
    temp: NamedTempFile,
    /// After `temp`: it goes once that has.
    _note: Option<PartNote>,
    target: PathBuf,
    written: u64,
}

impl PartFile {
    /// Starts a file that will become `target`. Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] when the folder cannot take a new file.
    pub fn create(target: &Path) -> Result<Self, PersistError> {
        Self::start(target, PartNote::new)
    }

    /// As [`Self::create`], with the note in `notes`.
    #[cfg(test)]
    pub(crate) fn create_noted(target: &Path, notes: &Path) -> Result<Self, PersistError> {
        Self::start(target, |part| PartNote::new_in(notes, part))
    }

    fn start(
        target: &Path,
        note: impl FnOnce(&Path) -> Option<PartNote>,
    ) -> Result<Self, PersistError> {
        let dir = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let temp = tempfile::Builder::new()
            // Short and fixed, so any name the folder takes fits once the
            // random part and the suffix are added.
            .prefix(PART_PREFIX)
            .suffix(PART_SUFFIX)
            .tempfile_in(dir)
            .map_err(io_err)?;
        Ok(Self {
            _note: note(temp.path()),
            temp,
            target: target.to_path_buf(),
            written: 0,
        })
    }

    /// Appends `bytes`. Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`], for example a full disk.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), PersistError> {
        self.temp.write_all(bytes).map_err(io_err)?;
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

    /// Syncs what was written, which leaves [`Self::commit`] little to do.
    /// Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`].
    pub fn sync(&self) -> Result<(), PersistError> {
        self.temp.as_file().sync_all().map_err(io_err)
    }

    /// Syncs the file, marks it as downloaded (Windows) and renames it over
    /// the target (replacing a file the user chose to overwrite). Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`]; the partial file is removed on failure.
    pub fn commit(self) -> Result<(), PersistError> {
        self.temp.as_file().sync_all().map_err(io_err)?;
        // A folder that cannot keep the mark still takes the file.
        if let Err(e) = owncord_platform::mark_downloaded(self.temp.path()) {
            tracing::debug!(error = %e, "the download mark was not written");
        }
        let renamed = self.temp.persist(&self.target);
        renamed.map(drop).map_err(|e| io_err(e.error))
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

    /// The name of what somebody sent does not go into the log, nor where
    /// the user saves.
    #[test]
    fn an_error_names_neither_the_file_nor_the_folder() {
        let d = dir("error").join("gone");
        let error = PartFile::create(&d.join("scan-passport.pdf")).unwrap_err();
        let text = format!("{error} {error:?}");
        assert!(text.contains("a saved file"), "{text}");
        assert!(!text.contains("passport"), "{text}");
        assert!(!text.contains("oc-part"), "{text}");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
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
