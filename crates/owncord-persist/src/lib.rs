//! `owncord-persist` (L1).
//!
//! Owns: Data, cache and log directories; atomic writes (temp file, fsync,
//! rename, directory fsync); versioned JSON documents with migrations; the
//! sealed outbox/drafts file; the writer task with its own stop message; the
//! size-capped blob cache.
//!
//! Never: Does not know what the data means; no network.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
//!
//! Among its parts are [`paths`], [`atomic`] writes, versioned [`document`]s, the
//! [`writer`] task, the [`pins`] file document (section 11, TLS-12), the
//! voice [`identity_pins`] document, the saved-server [`profiles`]
//! document (section 4.9), the [`settings`] document (section 10.6), the
//! [`notify_choices`] document, the saved call volumes ([`peer_volumes`]),
//! the sites whose links open without asking ([`trusted_sites`]),
//! the warm-start [`snapshot`] (O-08) and the [`unsent`] text document
//! (section 11.3).

pub mod atomic;
pub mod blobs;
pub mod document;
mod error;
pub mod games;
pub mod identity_pins;
pub mod import_state;
pub mod layout;
pub mod logs;
mod notices;
pub mod notify_choices;
pub mod part_file;
pub mod paths;
pub mod peer_volumes;
pub mod pins;
pub mod profiles;
pub mod settings;
pub mod snapshot;
pub mod theme_pictures;
pub mod themes;
pub mod trusted_sites;
pub mod unsent;
pub mod update_state;
pub mod web_storage;
pub mod writer;

pub use atomic::{
    MAX_DOCUMENT_BYTES, StagedWrite, read_capped, remove_account_dirs, remove_dir_if_present,
    remove_stale_temps, write_atomic,
};
pub use blobs::{
    BLOBS_DIR, BlobCache, DEFAULT_BLOB_CACHE_BYTES, MAX_BLOB_BYTES, clear_blob_folders,
    valid_blob_key,
};
pub use document::{Access, DocFile, Document, Migration, MigrationError};
pub use error::PersistError;
pub use games::{
    AddedGame, GamesFile, MAX_ADDED_GAMES, MAX_GAME_CHOICES, MAX_GAME_NAME_CHARS,
    MAX_GAME_PATH_CHARS, MAX_SEEN_GAMES,
};
pub use identity_pins::{
    IdentityPinFile, MAX_IDENTITY_PIN_ENTRIES, MAX_IDENTITY_PIN_ENTRIES_PER_SERVER,
    MAX_IDENTITY_PIN_KEY_BYTES, MAX_IDENTITY_PIN_VALUE_BYTES,
};
pub use import_state::ImportStateFile;
pub use layout::{
    LayoutFile, MAX_FOLDER_NAME_CHARS, MAX_LAYOUT_FIELD_BYTES, MAX_LAYOUT_GROUPS,
    MAX_LAYOUT_SERVERS, MAX_LAYOUT_STICKERS, MAX_LAYOUT_TABS, MAX_WINDOW_OFFSET, MAX_WINDOW_SIDE,
    ServerLayout, TabFolder, TabPlace, WindowPlace,
};
pub use logs::{LOG_FILE_BYTES, LOG_FILES, RollingLog, ensure_log_dir};
pub use notices::third_party_notices;
pub use notify_choices::{
    MAX_NOTIFY_CHANNELS, MAX_NOTIFY_FIELD_BYTES, MAX_NOTIFY_SERVERS, NotifyChoicesFile,
    NotifyServerEntry,
};
pub use part_file::PartFile;
pub use paths::{
    AppPaths, CURRENT_CLIENT_ID, current_client_data_dir, downloads_dir, home_dir, server_key_hash,
};
pub use peer_volumes::{
    MAX_VOLUME_SERVER_KEY_BYTES, MAX_VOLUME_SERVERS, MAX_VOLUMES_PER_SERVER, PeerVolumeFile,
    SavedVolume,
};
pub use pins::{MAX_PIN_ENTRIES, MAX_PIN_KEY_BYTES, MAX_PIN_VALUE_BYTES, PinFile};
pub use profiles::{
    MAX_PROFILE_ACCOUNTS, MAX_PROFILE_FIELD_BYTES, MAX_PROFILES, ProfileEntry, ProfileFile,
};
pub use settings::{MAX_SETTINGS_ENTRIES, MAX_SETTINGS_KEY_BYTES, SettingsFile};
pub use snapshot::{
    MAX_SNAPSHOT_CHANNELS, MAX_SNAPSHOT_NAME_BYTES, SnapshotChannel, SnapshotFile, SnapshotTimer,
    SnapshotUnread,
};
pub use theme_pictures::{MAX_THEME_PICTURE_BYTES, ThemePictureDir};
pub use themes::{
    MAX_THEME_COLORS, MAX_THEME_NAME_CHARS, MAX_THEMES, SavedTheme, ThemePicture, ThemeTrial,
    ThemesFile, valid_theme_id,
};
pub use trusted_sites::{MAX_TRUSTED_SITE_BYTES, MAX_TRUSTED_SITES, TrustedSitesFile};
pub use unsent::{UnsentDraft, UnsentFile, UnsentGif, UnsentMention, UnsentReply, UnsentSend};
pub use web_storage::{
    MAX_WEB_STORAGE_COPY_BYTES, MAX_WEB_STORAGE_ENTRIES, MAX_WEB_STORAGE_VALUE_BYTES, WebStore,
    current_client_web_stores, read_web_store, web_stores_in,
};
pub use writer::{PersistWriter, WRITER_QUEUE_CAPACITY, WriterError, WriterHandle};
