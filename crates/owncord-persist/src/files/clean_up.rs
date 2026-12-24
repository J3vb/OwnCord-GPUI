//! What a run that ended badly left behind: temp files beside our own
//! documents, and part files of downloads. The temp files lie in our own
//! folders. A part file lies wherever the user saves to, so while one exists
//! a note in `<data>/parts` holds its path, and only what a note names is
//! deleted.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::atomic::{is_random_part, read_capped, remove_stale_temps, write_atomic};
use crate::blobs::account_folders;
use crate::paths::{AppPaths, ensure_dir};

pub(crate) const PART_PREFIX: &str = ".owncord-";
pub(crate) const PART_SUFFIX: &str = ".part";

/// Most notes looked at in one start; the rest waits for the next.
const MAX_NOTES: usize = 256;
/// The longest path a note may hold, in bytes.
const MAX_PATH_BYTES: u64 = 64 * 1024;

/// Where part files are noted, once [`clean_up`] ran.
static NOTES: OnceLock<PathBuf> = OnceLock::new();

/// Deletes what the last run left unfinished, and notes the part files of
/// this one. Once, at the start: only for the process that has the data
/// folder to itself, and before anything is opened, since a file being
/// written looks the same. Part files go on a thread of their own: their disk
/// may be slow or away.
pub fn clean_up(paths: &AppPaths) {
    let mut ours = vec![
        paths.config_dir().to_path_buf(),
        paths.data_dir().to_path_buf(),
        paths.logs_dir(),
        paths.sign_ins_dir(),
        paths.theme_pictures_dir(),
    ];
    let dir = paths.data_dir().join("parts");
    ours.push(dir.clone());
    // The blob cache cleans its own folder when it opens.
    ours.extend(account_folders(paths.data_dir()).0);
    let removed: usize = ours
        .iter()
        .map(|dir| remove_stale_temps(dir).unwrap_or_default())
        .sum();
    if removed > 0 {
        tracing::info!(removed, "unfinished files of an earlier run were removed");
    }
    let left = notes(&dir);
    // Set once: a second call must not take the parts of this run.
    if NOTES.set(dir).is_err() || left.is_empty() {
        return;
    }
    let work = move || {
        let removed = left.iter().filter(|note| settle(note)).count();
        tracing::info!(
            removed,
            "unfinished downloads of an earlier run were removed"
        );
    };
    let thread = std::thread::Builder::new().name("clean-up".into());
    if let Err(e) = thread.spawn(work) {
        tracing::warn!(error = %e, "unfinished downloads were not looked for");
    }
}

/// The notes in `dir`.
fn notes(dir: &Path) -> Vec<PathBuf> {
    let list = std::fs::read_dir(dir).into_iter().flatten().flatten();
    list.filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| is_part_file(p))
        .take(MAX_NOTES)
        .collect()
}

/// Whether `path` has a name that a part file gets.
#[must_use]
pub fn is_part_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(PART_PREFIX))
        .and_then(|n| n.strip_suffix(PART_SUFFIX))
        .is_some_and(is_random_part)
}

/// Deletes the part file that `note` names, and then the note, which stays
/// while the part does. Returns whether a part went.
fn settle(note: &Path) -> bool {
    let text = read_capped(note, MAX_PATH_BYTES).ok().flatten();
    let part = text
        .and_then(|t| String::from_utf8(t).ok())
        .map(PathBuf::from);
    let part = part.filter(|p| p.is_absolute() && p.file_name() == note.file_name());
    let removed = part
        .as_ref()
        .is_some_and(|p| is_file(p) && std::fs::remove_file(p).is_ok());
    if !part.is_some_and(|p| is_file(&p)) {
        drop(std::fs::remove_file(note));
    }
    removed
}

/// Whether a file, not a link, is at `path`; also when its disk does not say.
fn is_file(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// The note of a part file. It goes when this is dropped, unless the part
/// file is still there.
#[derive(Debug)]
pub(crate) struct PartNote {
    note: PathBuf,
    part: PathBuf,
}

impl PartNote {
    /// Notes `part`, a new part file. `None` when it cannot be noted, or
    /// before [`clean_up`] ran: the download goes on all the same.
    pub(crate) fn new(part: &Path) -> Option<Self> {
        Self::new_in(NOTES.get()?, part)
    }

    pub(crate) fn new_in(dir: &Path, part: &Path) -> Option<Self> {
        let part = std::path::absolute(part).ok()?;
        let (note, path) = (dir.join(part.file_name()?), part.to_str()?.to_owned());
        ensure_dir(dir)
            .and_then(|()| write_atomic(&note, path.as_bytes()))
            .inspect_err(|e| tracing::debug!(error = %e, "a part file was not noted"))
            .ok()?;
        Some(Self { note, part })
    }
}

impl Drop for PartNote {
    fn drop(&mut self) {
        if !is_file(&self.part) {
            drop(std::fs::remove_file(&self.note));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::part_file::PartFile;

    /// A folder to save to and one for the notes.
    fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (saved, noted) = (root.path().join("saved"), root.path().join("parts"));
        std::fs::create_dir(&saved).unwrap();
        (root, saved, noted)
    }

    fn count(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_part_is_noted_only_while_it_exists() {
        let (_root, saved, noted) = folders();
        let start = |name: &str| PartFile::create_noted(&saved.join(name), &noted).unwrap();
        let (kept, given_up) = (start("a.zip"), start("b.zip"));
        assert_eq!(notes(&noted).len(), 2);
        kept.commit().unwrap();
        assert_eq!(notes(&noted).len(), 1);
        drop(given_up);
        assert_eq!((count(&noted), count(&saved)), (0, 1));
    }

    #[test]
    fn a_part_of_a_run_that_ended_badly_goes_and_nothing_else_does() {
        let (_root, saved, noted) = folders();
        let mut part = PartFile::create_noted(&saved.join("a.zip"), &noted).unwrap();
        part.write(b"half").unwrap();
        // The process ends here: nothing is dropped.
        std::mem::forget(part);
        std::fs::write(saved.join(".owncord-abc123.part"), b"another's").unwrap();
        std::fs::write(saved.join("a.zip"), b"old").unwrap();
        assert_eq!(count(&saved), 3);
        let left = notes(&noted);
        assert_eq!(left.len(), 1);
        assert!(settle(&left[0]));
        assert_eq!((count(&noted), count(&saved)), (0, 2));
        assert!(!settle(&left[0]), "a second look finds nothing");
    }

    #[test]
    fn a_note_deletes_only_a_part_of_its_own_name() {
        let (_root, saved, noted) = folders();
        std::fs::create_dir(&noted).unwrap();
        let name = ".owncord-abc123.part";
        let other = saved.join("photo.jpg");
        std::fs::write(&other, b"x").unwrap();
        let folder = saved.join(name);
        std::fs::create_dir(&folder).unwrap();
        for text in [other.to_str().unwrap(), folder.to_str().unwrap(), name, ""] {
            let note = noted.join(name);
            std::fs::write(&note, text).unwrap();
            assert!(!settle(&note), "{text}");
            assert!(!note.exists(), "{text}");
        }
        assert!(other.exists() && folder.exists());
        // Not a note of ours.
        std::fs::write(noted.join("readme.txt"), b"x").unwrap();
        assert!(notes(&noted).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_with_the_name_of_a_part_stays() {
        let (_root, saved, noted) = folders();
        std::fs::create_dir(&noted).unwrap();
        let link = saved.join(".owncord-abc123.part");
        std::os::unix::fs::symlink(saved.join("target"), &link).unwrap();
        let note = noted.join(".owncord-abc123.part");
        std::fs::write(&note, link.to_str().unwrap()).unwrap();
        assert!(!settle(&note));
        assert!(std::fs::symlink_metadata(&link).is_ok());
    }

    #[test]
    fn the_start_removes_unfinished_documents_and_downloads() {
        let (root, saved, _) = folders();
        let paths = AppPaths::from_root(root.path());
        paths.ensure_dirs().unwrap();
        let account = paths.data_dir().join("accounts/ab/7");
        std::fs::create_dir_all(&account).unwrap();
        for dir in [paths.config_dir(), &account] {
            std::fs::write(dir.join(".unsent.sealed.x1Y2z3.tmp"), b"half").unwrap();
        }
        let noted = paths.data_dir().join("parts");
        let part = PartFile::create_noted(&saved.join("a.zip"), &noted).unwrap();
        std::mem::forget(part);
        clean_up(&paths);
        assert_eq!((count(paths.config_dir()), count(&account)), (0, 0));
        // The part goes on a thread.
        let start = std::time::Instant::now();
        while count(&saved) + count(&noted) > 0 {
            assert!(start.elapsed().as_secs() < 10, "the part is still there");
            std::thread::yield_now();
        }
    }
}
