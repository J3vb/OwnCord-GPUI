//! The log files (DIAG-5): `<name>.log` and the older `<name>.1.log`,
//! `<name>.2.log` and so on in the log folder, owner-only, each up to a set
//! size. The folder never holds more than the set number of files of a name.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use owncord_platform::restrict_to_owner;

use crate::error::{PersistError, file_name, io_err};

/// Files kept of the client's log, the one in use included (DIAG-5).
pub const LOG_FILES: usize = 5;

/// The size a log file is closed at (DIAG-5).
pub const LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;

/// One log, spread over a few files. A write goes to the disk at once and
/// blocks; use it behind a writer thread.
#[derive(Debug)]
pub struct RollingLog {
    dir: PathBuf,
    name: &'static str,
    files: usize,
    max: u64,
    file: File,
    size: u64,
}

impl RollingLog {
    /// Opens the log `name` in `dir`, which is made when missing, and goes
    /// on after what the last run wrote. Keeps `files` files (at least one)
    /// of `max` bytes.
    ///
    /// # Errors
    ///
    /// [`PersistError`] when the folder or the file cannot be made, opened
    /// or kept to the owner.
    pub fn open(
        dir: &Path,
        name: &'static str,
        files: usize,
        max: u64,
    ) -> Result<Self, PersistError> {
        ensure_log_dir(dir)?;
        let path = path_of(dir, name, 0);
        let file = open_append(&path)?;
        let size = file.metadata().map_err(io_err(&path))?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            name,
            files: files.max(1),
            max,
            file,
            size,
        })
    }

    /// The files of the log `name` in `dir`, oldest first, that exist.
    #[must_use]
    pub fn paths(dir: &Path, name: &str, files: usize) -> Vec<PathBuf> {
        (0..files)
            .rev()
            .map(|n| path_of(dir, name, n))
            .filter(|p| p.is_file())
            .collect()
    }

    /// Empties the log: the older files go, the one in use starts again.
    ///
    /// # Errors
    ///
    /// The OS error of the first file that could not be emptied; the others
    /// are done all the same.
    pub fn clear(&mut self) -> io::Result<()> {
        let mut result = empty(&path_of(&self.dir, self.name, 0));
        self.size = 0;
        for n in 1..self.files {
            match std::fs::remove_file(path_of(&self.dir, self.name, n)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound && result.is_ok() => {
                    result = Err(e);
                }
                _ => {}
            }
        }
        result
    }

    /// Closes the file in use and starts the next one. When the names cannot
    /// be moved up (another program holds one) or the next file does not
    /// open, the file in use is emptied instead, so the log never grows past
    /// its size.
    fn roll(&mut self) -> io::Result<()> {
        let moved = (1..self.files).rev().try_for_each(|n| {
            match std::fs::rename(
                path_of(&self.dir, self.name, n - 1),
                path_of(&self.dir, self.name, n),
            ) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        });
        let next = (self.files > 1 && moved.is_ok())
            .then(|| open_append(&path_of(&self.dir, self.name, 0)).ok())
            .flatten();
        match next {
            Some(file) => self.file = file,
            None => empty(&path_of(&self.dir, self.name, 0))?,
        }
        self.size = 0;
        Ok(())
    }
}

impl Write for RollingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if self.size > 0 && self.size.saturating_add(len) > self.max {
            self.roll()?;
        }
        self.file.write_all(buf)?;
        self.size = self.size.saturating_add(len);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Makes the log folder, owner-only.
///
/// # Errors
///
/// [`PersistError::Io`] or [`PersistError::Permissions`].
pub fn ensure_log_dir(dir: &Path) -> Result<(), PersistError> {
    std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    restrict(dir)
}

fn path_of(dir: &Path, name: &str, n: usize) -> PathBuf {
    if n == 0 {
        dir.join(format!("{name}.log"))
    } else {
        dir.join(format!("{name}.{n}.log"))
    }
}

fn open_append(path: &Path) -> Result<File, PersistError> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(io_err(path))?;
    restrict(path)?;
    Ok(file)
}

/// Empties a file that is also open for appending. Windows refuses this on
/// the appending handle itself (G-585).
fn empty(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.set_len(0)
}

fn restrict(path: &Path) -> Result<(), PersistError> {
    restrict_to_owner(path).map_err(|source| PersistError::Permissions {
        file: file_name(path),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    #[test]
    fn a_full_file_makes_room_and_the_oldest_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let mut log = RollingLog::open(&dir, "client", 3, 8).unwrap();
        for line in ["one..\n", "two..\n", "three\n", "four.\n"] {
            log.write_all(line.as_bytes()).unwrap();
        }
        assert_eq!(text(&dir, "client.log"), "four.\n");
        assert_eq!(text(&dir, "client.1.log"), "three\n");
        assert_eq!(text(&dir, "client.2.log"), "two..\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        for path in RollingLog::paths(&dir, "client", 3) {
            assert!(owncord_platform::is_owner_only(&path).unwrap());
        }
        assert!(owncord_platform::is_owner_only(&dir).unwrap());
    }

    #[test]
    fn a_new_run_goes_on_where_the_last_one_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = RollingLog::open(tmp.path(), "client", 2, 8).unwrap();
        log.write_all(b"one..\n").unwrap();
        drop(log);
        let mut log = RollingLog::open(tmp.path(), "client", 2, 8).unwrap();
        log.write_all(b"two..\n").unwrap();
        assert_eq!(text(tmp.path(), "client.1.log"), "one..\n");
        assert_eq!(text(tmp.path(), "client.log"), "two..\n");
    }

    #[test]
    fn a_line_longer_than_a_file_is_still_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = RollingLog::open(tmp.path(), "client", 2, 4).unwrap();
        log.write_all(b"longer than four\n").unwrap();
        assert_eq!(text(tmp.path(), "client.log"), "longer than four\n");
    }

    #[test]
    fn a_name_that_cannot_move_empties_the_file_instead() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = RollingLog::open(tmp.path(), "client", 2, 8).unwrap();
        // A folder in the way: nothing can take its name.
        std::fs::create_dir_all(tmp.path().join("client.1.log/x")).unwrap();
        log.write_all(b"one..\n").unwrap();
        log.write_all(b"two..\n").unwrap();
        assert_eq!(text(tmp.path(), "client.log"), "two..\n");
    }

    #[test]
    fn clearing_leaves_one_empty_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = RollingLog::open(tmp.path(), "events", 2, 8).unwrap();
        log.write_all(b"one..\n").unwrap();
        log.write_all(b"two..\n").unwrap();
        log.clear().unwrap();
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        log.write_all(b"new\n").unwrap();
        assert_eq!(text(tmp.path(), "events.log"), "new\n");
    }
}
