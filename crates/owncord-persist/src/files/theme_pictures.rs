//! `<data>/themes/<id>.jpg`: the background pictures of the user's own
//! themes, each a copy this app made.

use std::path::PathBuf;

use crate::atomic::{read_capped, write_atomic};
use crate::error::{PersistError, io_err};
use crate::themes::valid_theme_id;

/// Largest picture read back.
pub const MAX_THEME_PICTURE_BYTES: u64 = 16 * 1024 * 1024;

const EXTENSION: &str = "jpg";

/// The folder of the pictures. It is made with the first one.
#[derive(Debug, Clone)]
pub struct ThemePictureDir {
    dir: PathBuf,
}

impl ThemePictureDir {
    /// The pictures in `dir`.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, id: &str) -> Option<PathBuf> {
        valid_theme_id(id).then(|| self.dir.join(format!("{id}.{EXTENSION}")))
    }

    /// Writes the picture `id`.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] or [`PersistError::Permissions`].
    pub fn save(&self, id: &str, bytes: &[u8]) -> Result<(), PersistError> {
        let odd = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
        let path = self.path(id).ok_or_else(|| io_err(&self.dir)(odd()))?;
        crate::paths::ensure_dir(&self.dir)?;
        write_atomic(&path, bytes)
    }

    /// The picture `id`, if it is there.
    #[must_use]
    pub fn load(&self, id: &str) -> Option<Vec<u8>> {
        read_capped(&self.path(id)?, MAX_THEME_PICTURE_BYTES).ok()?
    }

    /// Deletes every picture but those named in `ids`. What cannot be
    /// deleted now goes the next time.
    pub fn keep_only(&self, ids: &[String]) {
        let Ok(list) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in list.flatten() {
            let path = entry.path();
            let ours = path.extension().is_some_and(|e| e == EXTENSION);
            let kept = path
                .file_stem()
                .is_some_and(|s| ids.iter().any(|id| s == id.as_str()));
            if ours && !kept {
                std::fs::remove_file(&path).ok();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_kept_by_name_and_the_rest_goes() {
        let root = tempfile::tempdir().unwrap();
        let dir = ThemePictureDir::new(root.path().join("themes"));
        // Nothing there yet, not even the folder.
        dir.keep_only(&[]);
        assert!(dir.load("a").is_none());
        dir.save("a", b"one").unwrap();
        dir.save("b", b"two").unwrap();
        std::fs::write(root.path().join("themes/notes.txt"), b"x").unwrap();
        dir.keep_only(&["b".to_owned()]);
        assert!(dir.load("a").is_none());
        assert_eq!(dir.load("b").unwrap(), b"two");
        assert!(root.path().join("themes/notes.txt").exists());
    }

    #[test]
    fn a_name_never_leaves_the_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = ThemePictureDir::new(root.path().join("themes"));
        for odd in ["", "..", "../a", "a/b", "A"] {
            assert!(dir.save(odd, b"x").is_err(), "{odd}");
            assert!(dir.load(odd).is_none(), "{odd}");
        }
    }
}
