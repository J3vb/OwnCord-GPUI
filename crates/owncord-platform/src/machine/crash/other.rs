//! No handler: the file stays empty.

use std::io;
use std::path::Path;

use super::note_file;

/// Stands for the handler that other systems have.
#[derive(Debug)]
pub struct CrashNote;

impl CrashNote {
    /// Empties the file at `path`, so that no earlier crash is read from it.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened.
    pub fn install(path: &Path) -> io::Result<Self> {
        note_file(path).map(|_| Self)
    }
}
