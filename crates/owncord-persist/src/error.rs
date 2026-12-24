//! Typed persistence errors (section 6.1).

use std::io;

/// Failure of a persistence operation. Carries the file name (not the full
/// path, which holds the user's home folder) and never the file content.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PersistError {
    /// An I/O operation on `file` failed.
    #[error("i/o error on {file}: {source}")]
    Io {
        /// File name the operation touched.
        file: String,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// `file` exists but is not a valid document; it is left untouched
    /// (TLS-12: never replaced by an empty store).
    #[error("{file} is corrupt")]
    Corrupt {
        /// File name.
        file: String,
    },
    /// `file` was written by a newer client; it is open read-only and saving
    /// is refused (section 11.2).
    #[error("{file} has version {found}, newer than the supported {supported}")]
    NewerVersion {
        /// File name.
        file: String,
        /// Version found on disk.
        found: u32,
        /// Highest version this build understands.
        supported: u32,
    },
    /// `file` could not be made owner-only.
    #[error("cannot restrict permissions of {file}: {source}")]
    Permissions {
        /// File name.
        file: String,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// `file` is larger than the read or write cap.
    #[error("{file} exceeds {cap} bytes")]
    TooLarge {
        /// File name.
        file: String,
        /// The cap in bytes.
        cap: u64,
    },
    /// Writing `file` has failed `attempts` times; its newest bytes are kept
    /// and retried by the writer task.
    #[error("{file} could not be written ({attempts} attempts so far)")]
    WriteFailing {
        /// File name.
        file: String,
        /// Failed attempts so far.
        attempts: u32,
    },
    /// No home directory could be determined for the user.
    #[error("no home directory")]
    NoHome,
}

/// The last component of `path`, for error messages.
pub(crate) fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map_or_else(|| String::from("?"), |n| n.to_string_lossy().into_owned())
}

pub(crate) fn io_err(path: &std::path::Path) -> impl FnOnce(io::Error) -> PersistError + '_ {
    move |source| PersistError::Io {
        file: file_name(path),
        source: without_path(source),
    }
}

/// The error without the path that `tempfile` adds to the system's: its kind
/// is what is left then.
fn without_path(e: io::Error) -> io::Error {
    if e.raw_os_error().is_none() && e.get_ref().is_some() {
        return e.kind().into();
    }
    e
}
