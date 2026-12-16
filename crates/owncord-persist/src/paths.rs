//! Data, config and cache directories (section 11.1).
//!
//! `%APPDATA%\OwnCordNative` and `%LOCALAPPDATA%\OwnCordNative` on Windows,
//! the XDG directories with `owncord-native` on Linux. None are shared with
//! the current client.

use std::path::{Path, PathBuf};

use crate::error::{PersistError, file_name, io_err};

/// Folder name under each base directory.
#[cfg(windows)]
pub const APP_DIR: &str = "OwnCordNative";
/// Folder name under each base directory.
#[cfg(not(windows))]
pub const APP_DIR: &str = "owncord-native";

/// The client's directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    config: PathBuf,
    data: PathBuf,
    cache: PathBuf,
}

impl AppPaths {
    /// The per-user directories for this OS (via `directories`).
    ///
    /// # Errors
    ///
    /// [`PersistError::NoHome`] when the OS reports no home directory.
    pub fn discover() -> Result<Self, PersistError> {
        let base = directories::BaseDirs::new().ok_or(PersistError::NoHome)?;
        Ok(Self {
            config: base.config_dir().join(APP_DIR),
            data: base.data_dir().join(APP_DIR),
            cache: base.cache_dir().join(APP_DIR),
        })
    }

    /// Directories under one root (`config/`, `data/`, `cache/`), for tests
    /// and portable runs.
    #[must_use]
    pub fn from_root(root: &Path) -> Self {
        Self {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
        }
    }

    /// Settings, profiles.
    #[must_use]
    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    /// Pins, identity pins, updater state, per-account data, logs.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    /// Image and attachment cache.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache
    }

    /// `<config>/settings.json`.
    #[must_use]
    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    /// `<config>/profiles.json`.
    #[must_use]
    pub fn profiles_file(&self) -> PathBuf {
        self.config.join("profiles.json")
    }

    /// `<data>/pins.json` (TLS-12).
    #[must_use]
    pub fn pins_file(&self) -> PathBuf {
        self.data.join("pins.json")
    }

    /// `<data>/identity_pins.json`.
    #[must_use]
    pub fn identity_pins_file(&self) -> PathBuf {
        self.data.join("identity_pins.json")
    }

    /// Creates the three directories, owner-only.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] or [`PersistError::Permissions`].
    pub fn ensure_dirs(&self) -> Result<(), PersistError> {
        for dir in [&self.config, &self.data, &self.cache] {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
            owncord_platform::restrict_to_owner(dir).map_err(|source| {
                PersistError::Permissions {
                    file: file_name(dir),
                    source,
                }
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_live_where_section_11_says() {
        let p = AppPaths::from_root(Path::new("/r"));
        assert_eq!(p.pins_file(), Path::new("/r/data/pins.json"));
        assert_eq!(p.settings_file(), Path::new("/r/config/settings.json"));
        assert_eq!(p.profiles_file(), Path::new("/r/config/profiles.json"));
    }

    #[test]
    fn discovered_dirs_end_in_the_app_folder() {
        if let Ok(p) = AppPaths::discover() {
            assert!(p.config_dir().ends_with(APP_DIR));
            assert!(p.data_dir().ends_with(APP_DIR));
            assert!(p.cache_dir().ends_with(APP_DIR));
        }
    }

    #[test]
    fn ensure_dirs_creates_owner_only_dirs() {
        let root = tempfile::tempdir().unwrap();
        let p = AppPaths::from_root(root.path());
        p.ensure_dirs().unwrap();
        for d in [p.config_dir(), p.data_dir(), p.cache_dir()] {
            assert!(owncord_platform::is_owner_only(d).unwrap());
        }
        // Idempotent.
        p.ensure_dirs().unwrap();
    }
}
