//! The warm-start snapshot of one account,
//! `<data>/accounts/<server-key-hash>/<userId>/snapshot.json` (section 11,
//! O-08): the channel tree, the unread counters and the last channel, so
//! the next start shows them before the server answers. No message bodies.
//!
//! Persistence only: `owncord-client` decides what goes in and what a row
//! means. The file is disposable: one that is corrupt, too large or written
//! by a newer client is moved aside and the server rebuilds the state.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::atomic::{MAX_DOCUMENT_BYTES, read_capped};
use crate::document::{Access, DocFile, Document, Migration};
use crate::error::PersistError;

/// Most channels kept; a larger tree keeps its first rows in sidebar order.
pub const MAX_SNAPSHOT_CHANNELS: usize = 2_000;
/// Longest channel or category name kept, in bytes.
pub const MAX_SNAPSHOT_NAME_BYTES: usize = 400;

/// The file name in the account directory.
pub const SNAPSHOT_FILE: &str = "snapshot.json";

/// The name a set-aside snapshot gets (the previous one is replaced).
pub const SNAPSHOT_SET_ASIDE: &str = "snapshot.json.set-aside";

/// One channel of the tree. Permissions and the topic are not kept: the
/// server sends them again at `ready`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotChannel {
    /// Channel id.
    pub id: i64,
    /// Display name.
    pub name: String,
    /// The wire type (`text`, `voice`, `announcement`, `forum`).
    pub kind: String,
    /// Category id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_id: Option<i64>,
    /// Category name as the channel carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Category sort position.
    #[serde(default)]
    pub category_position: i64,
    /// Sort position in the category.
    #[serde(default)]
    pub position: i64,
    /// NSFW label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nsfw: bool,
    /// Lock flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// The viewer consented to the NSFW label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nsfw_acknowledged: bool,
}

/// One channel's unread counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotUnread {
    /// The channel.
    pub channel: i64,
    /// Unread messages.
    #[serde(default)]
    pub unread: u32,
    /// Unread mentions.
    #[serde(default)]
    pub mentions: u32,
    /// The read pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read: Option<i64>,
    /// The newest message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<i64>,
}

/// The snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotFile {
    /// The channel tree, in sidebar order.
    #[serde(default)]
    pub channels: Vec<SnapshotChannel>,
    /// Counters of the channels that have them.
    #[serde(default)]
    pub unread: Vec<SnapshotUnread>,
    /// The channel open in the main pane last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_channel: Option<i64>,
    /// The user's Idle was chosen, not automatic.
    #[serde(default)]
    pub idle_chosen: bool,
    /// The user's status ends by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_timer: Option<SnapshotTimer>,
    /// The last status chosen on this computer that the server took, by when
    /// it was chosen, Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_told: Option<i64>,
}

/// A status the user chose for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotTimer {
    /// The status, as the server spells it.
    pub status: String,
    /// When Online comes back, Unix ms.
    pub until_ms: i64,
}

impl Document for SnapshotFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &[
        "channels",
        "unread",
        "last_channel",
        "idle_chosen",
        "status_timer",
        "status_told",
    ];

    fn migrations() -> &'static [Migration] {
        &[]
    }

    /// The size limit of the file is the only cap.
    fn within_bounds(&self) -> bool {
        true
    }
}

impl SnapshotFile {
    /// The snapshot in `dir`. A missing file or one that cannot be read
    /// gives `None`; a corrupt, too large or newer file is renamed to
    /// [`SNAPSHOT_SET_ASIDE`] first. Blocking.
    #[must_use]
    pub fn load_or_set_aside(dir: &Path) -> Option<Self> {
        let path = dir.join(SNAPSHOT_FILE);
        let bytes = match read_capped(&path, MAX_DOCUMENT_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return None,
            Err(PersistError::TooLarge { .. }) => {
                set_aside(&path);
                return None;
            }
            Err(_) => return None,
        };
        match DocFile::<Self>::decode(&path, &bytes) {
            Ok(doc) if doc.access() == Access::ReadWrite => Some(doc.value),
            Ok(_) | Err(_) => {
                set_aside(&path);
                None
            }
        }
    }

    /// The bytes to write: the fields and the current `version`.
    ///
    /// # Errors
    ///
    /// [`PersistError::Corrupt`] if the value does not serialize.
    pub fn encode(&self) -> Result<Vec<u8>, PersistError> {
        let corrupt = || PersistError::Corrupt {
            file: SNAPSHOT_FILE.to_owned(),
        };
        let Value::Object(mut fields) = serde_json::to_value(self).map_err(|_| corrupt())? else {
            return Err(corrupt());
        };
        fields.insert("version".to_owned(), Value::from(Self::VERSION));
        serde_json::to_vec(&Value::Object(fields)).map_err(|_| corrupt())
    }

    /// The file in `dir`.
    #[must_use]
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join(SNAPSHOT_FILE)
    }
}

/// A failed rename leaves the file; the next save replaces it.
fn set_aside(path: &Path) {
    let _ = std::fs::rename(path, path.with_file_name(SNAPSHOT_SET_ASIDE));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SnapshotFile {
        SnapshotFile {
            channels: vec![SnapshotChannel {
                id: 5,
                name: "general".into(),
                kind: "text".into(),
                category_id: Some(2),
                category: Some("Chat".into()),
                category_position: 1,
                position: 3,
                nsfw: false,
                private: true,
                nsfw_acknowledged: false,
            }],
            unread: vec![SnapshotUnread {
                channel: 5,
                unread: 4,
                mentions: 1,
                last_read: Some(90),
                last_message: Some(94),
            }],
            last_channel: Some(5),
            idle_chosen: true,
            status_timer: Some(SnapshotTimer {
                status: "dnd".to_owned(),
                until_ms: 1_800_000_000_000,
            }),
            status_told: Some(1_799_000_000_000),
        }
    }

    #[test]
    fn round_trips_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = sample().encode().unwrap();
        crate::write_atomic(&SnapshotFile::path_in(dir.path()), &bytes).unwrap();
        assert_eq!(SnapshotFile::load_or_set_aside(dir.path()), Some(sample()));
        assert!(owncord_platform::is_owner_only(&SnapshotFile::path_in(dir.path())).unwrap());
    }

    #[test]
    fn a_missing_file_is_none_and_nothing_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(SnapshotFile::load_or_set_aside(dir.path()), None);
        assert!(!dir.path().join(SNAPSHOT_SET_ASIDE).exists());
    }

    #[test]
    fn corrupt_and_newer_files_are_set_aside() {
        for body in [
            &b"{not json"[..],
            br#"{"version":9,"channels":[]}"#,
            br#"{"version":1,"channels":"x"}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = SnapshotFile::path_in(dir.path());
            std::fs::write(&path, body).unwrap();
            assert_eq!(SnapshotFile::load_or_set_aside(dir.path()), None);
            assert!(!path.exists());
            assert_eq!(
                std::fs::read(dir.path().join(SNAPSHOT_SET_ASIDE)).unwrap(),
                body
            );
        }
    }
}
