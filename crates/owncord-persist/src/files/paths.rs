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

/// The current (Tauri) client's bundle identifier: its app data folder is
/// `<data>/com.owncord.client` on every desktop OS.
pub const CURRENT_CLIENT_ID: &str = "com.owncord.client";

/// The current client's app data folder (its `settings.json`, `certs.json`,
/// `cert_web_pki.json` and `identity_pins.json`), for the one-time import
/// (section 11.4). Read only; `None` when the OS reports no home directory.
#[must_use]
pub fn current_client_data_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|base| base.data_dir().join(CURRENT_CLIENT_ID))
}

/// The user's home folder; `None` when the OS reports none.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|base| base.home_dir().to_path_buf())
}

/// Where a save dialog opens: the user's Downloads folder, else the home
/// folder, else the current folder.
#[must_use]
pub fn downloads_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .map(Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The directory name of a server key in `accounts/`: the lowercase hex
/// SHA-256 of the key, so a host never shows in a path and every key is a
/// safe name.
#[must_use]
pub fn server_key_hash(server_key: &str) -> String {
    use sha2::Digest;
    use std::fmt::Write;
    sha2::Sha256::digest(server_key.as_bytes()).iter().fold(
        String::with_capacity(64),
        |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        },
    )
}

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

    /// `<config>/notifications.json`: the user's levels and mutes per server.
    #[must_use]
    pub fn notifications_file(&self) -> PathBuf {
        self.config.join("notifications.json")
    }

    /// The window layout.
    #[must_use]
    pub fn layout_file(&self) -> PathBuf {
        self.config.join("layout.json")
    }

    /// `<config>/profiles.json`.
    #[must_use]
    pub fn profiles_file(&self) -> PathBuf {
        self.config.join("profiles.json")
    }

    /// `<config>/import.json`: whether the one-time import was answered.
    #[must_use]
    pub fn import_state_file(&self) -> PathBuf {
        self.config.join("import.json")
    }

    /// `<config>/themes.json`: the user's own themes.
    #[must_use]
    pub fn themes_file(&self) -> PathBuf {
        self.config.join("themes.json")
    }

    /// `<config>/games.json`: what the user decided about their games.
    #[must_use]
    pub fn games_file(&self) -> PathBuf {
        self.config.join("games.json")
    }

    /// `<data>/themes`: the background pictures of the user's own themes.
    #[must_use]
    pub fn theme_pictures_dir(&self) -> PathBuf {
        self.data.join("themes")
    }

    /// `<config>/peer_volumes.json`: the volume set for each person.
    #[must_use]
    pub fn peer_volumes_file(&self) -> PathBuf {
        self.config.join("peer_volumes.json")
    }

    /// `<config>/trusted_sites.json`: the sites whose links open without
    /// asking.
    #[must_use]
    pub fn trusted_sites_file(&self) -> PathBuf {
        self.config.join("trusted_sites.json")
    }

    /// `<data>/logs`: the log files (DIAG-5).
    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.data.join("logs")
    }

    /// `<data>/sign-ins/`: the sealed secrets of a computer without a
    /// keychain (KEY-4). There only once the user chose it.
    #[must_use]
    pub fn sign_ins_dir(&self) -> PathBuf {
        self.data.join("sign-ins")
    }

    /// `<data>/graphics-card.try`: there while the app starts on a graphics
    /// card the user picked.
    #[must_use]
    pub fn graphics_card_file(&self) -> PathBuf {
        self.data.join("graphics-card.try")
    }

    /// `<data>/update_state.json`: what the updater has seen (D-362).
    #[must_use]
    pub fn update_state_file(&self) -> PathBuf {
        self.data.join("update_state.json")
    }

    /// `<cache>/updates`: an installer while it is downloaded and checked.
    #[must_use]
    pub fn updates_dir(&self) -> PathBuf {
        self.cache.join("updates")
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

    /// `<data>/running-downloads`: a note about each download under way.
    #[must_use]
    pub fn running_downloads_dir(&self) -> PathBuf {
        self.data.join("running-downloads")
    }

    /// Every document written whole into the config and the data directory.
    #[must_use]
    pub fn documents(&self) -> [PathBuf; 12] {
        [
            self.settings_file(),
            self.notifications_file(),
            self.layout_file(),
            self.profiles_file(),
            self.import_state_file(),
            self.themes_file(),
            self.games_file(),
            self.peer_volumes_file(),
            self.trusted_sites_file(),
            self.update_state_file(),
            self.pins_file(),
            self.identity_pins_file(),
        ]
    }

    /// The per-account directories, `<data>/accounts/<server-key-hash>/<userId>/`
    /// (warm-start snapshot, sealed outbox) and
    /// `<cache>/accounts/<server-key-hash>/<userId>/` (image and attachment
    /// cache). `None` unless `server_key_hash` is 1 to 128 lowercase hex
    /// digits.
    #[must_use]
    pub fn account_dirs(&self, server_key_hash: &str, user_id: i64) -> Option<[PathBuf; 2]> {
        let hex = !server_key_hash.is_empty()
            && server_key_hash.len() <= 128
            && server_key_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !hex {
            return None;
        }
        let tail = Path::new("accounts")
            .join(server_key_hash)
            .join(user_id.to_string());
        Some([self.data.join(&tail), self.cache.join(&tail)])
    }

    /// Creates the three directories, owner-only. Nothing saved lives in
    /// the cache one, so it may fail: its error is then returned as `Ok`.
    ///
    /// # Errors
    ///
    /// The config or data directory that could not be prepared, with
    /// [`PersistError::Io`] or [`PersistError::Permissions`].
    pub fn ensure_dirs(&self) -> Result<Option<PersistError>, (PathBuf, PersistError)> {
        for dir in [&self.config, &self.data] {
            ensure_dir(dir).map_err(|e| (dir.clone(), e))?;
        }
        Ok(ensure_dir(&self.cache).err())
    }
}

/// Makes `dir`, owner-only.
pub(crate) fn ensure_dir(dir: &Path) -> Result<(), PersistError> {
    std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    owncord_platform::restrict_to_owner(dir).map_err(|source| PersistError::Permissions {
        file: file_name(dir),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::SNAPSHOT_FILE;
    use crate::unsent::UnsentFile;

    /// Under another name a file is an empty one to who used the app before
    /// (D-553).
    #[test]
    fn files_live_where_section_11_says() {
        let p = AppPaths::from_root(Path::new("/r"));
        for (path, expected) in [
            (p.settings_file(), "/r/config/settings.json"),
            (p.notifications_file(), "/r/config/notifications.json"),
            (p.layout_file(), "/r/config/layout.json"),
            (p.profiles_file(), "/r/config/profiles.json"),
            (p.import_state_file(), "/r/config/import.json"),
            (p.themes_file(), "/r/config/themes.json"),
            (p.games_file(), "/r/config/games.json"),
            (p.peer_volumes_file(), "/r/config/peer_volumes.json"),
            (p.trusted_sites_file(), "/r/config/trusted_sites.json"),
            (p.pins_file(), "/r/data/pins.json"),
            (p.identity_pins_file(), "/r/data/identity_pins.json"),
            (p.update_state_file(), "/r/data/update_state.json"),
            (p.graphics_card_file(), "/r/data/graphics-card.try"),
            (p.sign_ins_dir(), "/r/data/sign-ins"),
            (p.theme_pictures_dir(), "/r/data/themes"),
            (Path::new("/a").join(SNAPSHOT_FILE), "/a/snapshot.json"),
            (UnsentFile::path_in(Path::new("/a")), "/a/outbox.sealed"),
        ] {
            assert_eq!(path, Path::new(expected));
        }
    }

    #[test]
    fn account_dirs_are_per_server_and_user_and_refuse_odd_keys() {
        let p = AppPaths::from_root(Path::new("/r"));
        let [data, cache] = p.account_dirs("ab12", 7).unwrap();
        assert_eq!(data, Path::new("/r/data/accounts/ab12/7"));
        assert_eq!(cache, Path::new("/r/cache/accounts/ab12/7"));
        for bad in ["", "..", "AB12", "a/b", "ab 12"] {
            assert!(p.account_dirs(bad, 7).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn server_key_hashes_are_sha256_hex_and_valid_account_dirs() {
        assert_eq!(
            server_key_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let p = AppPaths::from_root(Path::new("/r"));
        assert!(
            p.account_dirs(&server_key_hash("chat.example.org:8443"), 7)
                .is_some()
        );
    }

    #[test]
    fn the_current_client_folder_is_never_ours() {
        if let (Some(theirs), Ok(ours)) = (current_client_data_dir(), AppPaths::discover()) {
            assert!(theirs.ends_with(CURRENT_CLIENT_ID));
            assert_ne!(theirs, ours.data_dir());
            assert_ne!(theirs, ours.config_dir());
        }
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
