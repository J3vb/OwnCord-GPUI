//! Atomic file writes (section 11.2): a temp file in the target's directory,
//! owner-only, `fsync`, rename over the target, then a directory `fsync` on
//! Unix so the rename itself survives a power loss.
//!
//! A crash before the rename leaves the old file intact plus a stale temp
//! file, which [`crate::clean_up`] deletes on the next start.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use crate::error::{PersistError, file_name, io_err};

/// Largest document read or written, in bytes.
pub const MAX_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;

/// Suffix of every temp file this module creates.
const TEMP_SUFFIX: &str = ".tmp";

/// Most stale temp files removed per call, so a hostile folder cannot make
/// start-up unbounded.
const MAX_STALE_REMOVALS: usize = 256;

fn temp_prefix(target: &Path) -> String {
    format!(".{}.", file_name(target))
}

/// A fully written and synced temp file that has not replaced its target
/// yet. Dropping it without [`StagedWrite::commit`] deletes the temp file.
#[derive(Debug)]
pub struct StagedWrite {
    temp: NamedTempFile,
    target: PathBuf,
}

impl StagedWrite {
    /// Writes `bytes` to a new owner-only temp file next to `target` and
    /// syncs it to disk.
    ///
    /// # Errors
    ///
    /// [`PersistError::TooLarge`] past [`MAX_DOCUMENT_BYTES`],
    /// [`PersistError::Permissions`], or [`PersistError::Io`].
    pub fn stage(target: &Path, bytes: &[u8]) -> Result<Self, PersistError> {
        let staged = Self::write(target, bytes)?;
        staged.temp.as_file().sync_all().map_err(io_err(target))?;
        Ok(staged)
    }

    fn write(target: &Path, bytes: &[u8]) -> Result<Self, PersistError> {
        let too_large = u64::try_from(bytes.len()).map_or(true, |n| n > MAX_DOCUMENT_BYTES);
        if too_large {
            return Err(PersistError::TooLarge {
                file: file_name(target),
                cap: MAX_DOCUMENT_BYTES,
            });
        }
        let dir = parent_dir(target);
        let mut temp = tempfile::Builder::new()
            .prefix(&temp_prefix(target))
            .suffix(TEMP_SUFFIX)
            .tempfile_in(dir)
            .map_err(io_err(target))?;
        owncord_platform::restrict_to_owner(temp.path()).map_err(|source| {
            PersistError::Permissions {
                file: file_name(target),
                source,
            }
        })?;
        temp.write_all(bytes).map_err(io_err(target))?;
        Ok(Self {
            temp,
            target: target.to_path_buf(),
        })
    }

    /// Renames the temp file over the target and syncs the directory.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`]; the temp file is removed on failure.
    pub fn commit(self) -> Result<(), PersistError> {
        let target = self.rename()?;
        sync_dir(parent_dir(&target)).map_err(io_err(&target))
    }

    fn rename(self) -> Result<PathBuf, PersistError> {
        let target = self.target;
        self.temp
            .persist(&target)
            .map_err(|e| io_err(&target)(e.error))?;
        Ok(target)
    }

    /// Simulates a crash between write and rename: the temp file stays on
    /// disk and the target is not touched.
    #[cfg(test)]
    pub(crate) fn crash_before_rename(self) -> PathBuf {
        match self.temp.keep() {
            Ok((_, path)) => path,
            Err(e) => e.file.path().to_path_buf(),
        }
    }
}

fn parent_dir(target: &Path) -> &Path {
    match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> std::io::Result<()> {
    // NTFS commits the rename with the file's metadata; Windows cannot open a
    // directory handle for FlushFileBuffers without backup semantics.
    Ok(())
}

/// Writes `bytes` to `target` atomically and owner-only.
///
/// # Errors
///
/// As [`StagedWrite::stage`] and [`StagedWrite::commit`].
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), PersistError> {
    StagedWrite::stage(target, bytes)?.commit()
}

/// As [`write_atomic`], but does not wait for the disk: a crash of the app
/// leaves the old or the new file whole, a power cut may leave an empty or a
/// torn one. For what can be had again (D-561).
///
/// # Errors
///
/// As [`write_atomic`].
pub fn write_atomic_unsynced(target: &Path, bytes: &[u8]) -> Result<(), PersistError> {
    StagedWrite::write(target, bytes)?.rename().map(drop)
}

/// Reads `path` whole, refusing files larger than `cap`. `Ok(None)` when the
/// file does not exist.
///
/// # Errors
///
/// [`PersistError::TooLarge`] or [`PersistError::Io`].
pub fn read_capped(path: &Path, cap: u64) -> Result<Option<Vec<u8>>, PersistError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(path)(e)),
    };
    let mut buf = Vec::new();
    // Read one byte past the cap to detect an oversized file without
    // trusting its reported length.
    file.take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(io_err(path))?;
    let too_large = u64::try_from(buf.len()).map_or(true, |n| n > cap);
    if too_large {
        return Err(PersistError::TooLarge {
            file: file_name(path),
            cap,
        });
    }
    Ok(Some(buf))
}

/// Removes the directory `dir` and everything in it; a missing directory is
/// success (sign-out and forget, section 3.5 step 4).
///
/// # Errors
///
/// [`PersistError::Io`] when something in it cannot be removed.
pub fn remove_dir_if_present(dir: &Path) -> Result<(), PersistError> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(dir)(e)),
    }
}

/// Removes an account's directories (`AppPaths::account_dirs`) and then
/// each parent (the server's folder) if that left it empty. Reports whether
/// every directory is gone.
pub fn remove_account_dirs(dirs: &[PathBuf]) -> bool {
    let mut all = true;
    for dir in dirs {
        all &= remove_dir_if_present(dir).is_ok();
        if let Some(parent) = dir.parent() {
            // Fails, harmlessly, while another account of the server is left.
            let _ = std::fs::remove_dir(parent);
        }
    }
    all
}

/// Whether `name` is one [`StagedWrite`] gives a temp file:
/// `.<target>.<random>.tmp`.
fn is_temp_name(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|n| n.strip_suffix(TEMP_SUFFIX))
        .and_then(|n| n.rsplit_once('.'))
        .is_some_and(|(target, random)| !target.is_empty() && is_random_part(random))
}

/// Whether `text` is what `tempfile` puts into a name.
pub(crate) fn is_random_part(text: &str) -> bool {
    text.len() == 6 && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Deletes the temp files interrupted writes left in `dir`, one of our own
/// folders. Those of a write under way look the same, so nothing may write
/// there yet. Returns how many were removed.
///
/// # Errors
///
/// [`PersistError::Io`] when the directory cannot be listed.
pub fn remove_stale_temps(dir: &Path) -> Result<usize, PersistError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        if removed >= MAX_STALE_REMOVALS {
            break;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if is_file && is_temp_name(&name) && std::fs::remove_file(entry.path()).is_ok() {
            removed = removed.saturating_add(1);
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_directory_takes_its_contents_and_a_missing_one_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let acct = dir.path().join("accounts").join("7");
        std::fs::create_dir_all(acct.join("blobs")).unwrap();
        std::fs::write(acct.join("outbox.sealed"), b"x").unwrap();
        remove_dir_if_present(&acct).unwrap();
        assert!(!acct.exists());
        remove_dir_if_present(&acct).unwrap();
    }

    #[test]
    fn write_replaces_atomically_and_owner_only() {
        for write in [write_atomic, write_atomic_unsynced] {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("pins.json");
            write(&target, b"one").unwrap();
            write(&target, b"two").unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), b"two");
            assert!(owncord_platform::is_owner_only(&target).unwrap());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            let huge = vec![0; usize::try_from(MAX_DOCUMENT_BYTES).unwrap() + 1];
            let refused = write(&target, &huge);
            assert!(matches!(refused, Err(PersistError::TooLarge { .. })));
            assert_eq!(std::fs::read(&target).unwrap(), b"two");
        }
    }

    #[test]
    fn crash_between_write_and_rename_keeps_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("pins.json");
        write_atomic(&target, b"old").unwrap();

        let staged = StagedWrite::stage(&target, b"new").unwrap();
        let leftover = staged.crash_before_rename();

        assert!(leftover.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(remove_stale_temps(dir.path()).unwrap(), 1);
        assert!(!leftover.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn stale_cleanup_ignores_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let others = [
            ".settings.json.abc.tmp",
            ".settings.json.abc123",
            ".abc123.tmp",
            "pins.json.tmp",
            "pins.json.abc123.tmp",
        ];
        for name in others {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join(".pins.json.abc123.tmp")).unwrap();
        assert_eq!(remove_stale_temps(dir.path()).unwrap(), 0);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            others.len() + 1
        );
        assert_eq!(remove_stale_temps(&dir.path().join("none")).unwrap(), 0);
    }

    #[test]
    fn dropped_stage_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.json");
        drop(StagedWrite::stage(&target, b"x").unwrap());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn read_cap_is_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.json");
        assert!(read_capped(&target, 4).unwrap().is_none());
        std::fs::write(&target, b"12345").unwrap();
        assert!(matches!(
            read_capped(&target, 4),
            Err(PersistError::TooLarge { cap: 4, .. })
        ));
        assert_eq!(read_capped(&target, 5).unwrap().unwrap(), b"12345");
    }
}
