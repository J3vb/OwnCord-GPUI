//! The lock on the data folder. Two launches can miss each other's instance
//! lock: one without the desktop's runtime folder (Linux), or one in a
//! second session of the same user (Windows). Both would write the same
//! files, so whoever has the data folder runs alone.

use std::fs::{File, TryLockError};
use std::path::Path;

/// Not `instance.lock`: without a runtime folder that is in the same place.
const FILE: &str = "data.lock";

/// What came of asking for the folder.
#[derive(Debug)]
pub(super) enum DataFolder {
    /// Ours until the file is closed; `None` where files cannot be locked,
    /// which must not keep the app from starting.
    Free(Option<File>),
    /// Another process has it.
    Taken,
}

/// Takes the lock in `dir`, which is made when it is missing.
pub(super) fn take(dir: &Path) -> DataFolder {
    // What does not work here is reported when the saved files are opened.
    let _ = std::fs::create_dir_all(dir);
    let _ = crate::restrict_to_owner(dir);
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let Ok(file) = options.open(dir.join(FILE)) else {
        return DataFolder::Free(None);
    };
    match file.try_lock() {
        Ok(()) => DataFolder::Free(Some(file)),
        Err(TryLockError::WouldBlock) => DataFolder::Taken,
        Err(TryLockError::Error(_)) => DataFolder::Free(None),
    }
}
