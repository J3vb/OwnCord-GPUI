//! The user's notification choices per server, `<config>/notifications.json`
//! (section 11.1): a level for the server, a level and a mute per channel.
//!
//! Persistence only: `owncord-client` decides what a choice does. Channel
//! ids are only unique within one server, so every choice sits under its
//! server's key.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most servers with choices.
pub const MAX_NOTIFY_SERVERS: usize = 256;
/// Most channel levels, and most mutes, kept per server.
pub const MAX_NOTIFY_CHANNELS: usize = 2_000;
/// Longest server key or level name in bytes.
pub const MAX_NOTIFY_FIELD_BYTES: usize = 300;

/// The choices for one server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyServerEntry {
    /// The server's level; absent when it follows the global one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Channels with a level of their own, by channel id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub channels: BTreeMap<i64, String>,
    /// Muted channels by id: the end in unix milliseconds, or `0` for a mute
    /// without one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub muted: BTreeMap<i64, i64>,
}

/// Every server's choices, by server key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyChoicesFile {
    /// The choices.
    #[serde(default)]
    pub servers: BTreeMap<String, NotifyServerEntry>,
}

impl Document for NotifyChoicesFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["servers"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl NotifyChoicesFile {
    /// Whether the file is within its caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        self.servers.len() <= MAX_NOTIFY_SERVERS
            && self.servers.iter().all(|(key, s)| {
                !key.is_empty()
                    && key.len() <= MAX_NOTIFY_FIELD_BYTES
                    && s.channels.len() <= MAX_NOTIFY_CHANNELS
                    && s.muted.len() <= MAX_NOTIFY_CHANNELS
                    && s.level
                        .iter()
                        .chain(s.channels.values())
                        .all(|l| l.len() <= MAX_NOTIFY_FIELD_BYTES)
            })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file holds no choices.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        let doc = DocFile::<Self>::load(path)?;
        if doc.value.within_bounds() {
            Ok(doc)
        } else {
            Err(PersistError::Corrupt {
                file: file_name(path),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_an_oversized_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notifications.json");
        let mut doc = NotifyChoicesFile::load(&file).unwrap();
        assert!(doc.value.servers.is_empty());
        let entry = NotifyServerEntry {
            level: Some("mentions".into()),
            channels: BTreeMap::from([(7, "all".into())]),
            muted: BTreeMap::from([(8, 0), (9, 1_800_000_000_000)]),
        };
        doc.value.servers.insert("chat.example".into(), entry);
        doc.save().unwrap();
        assert_eq!(
            NotifyChoicesFile::load(&file).unwrap().value,
            doc.value
        );

        let long = "k".repeat(MAX_NOTIFY_FIELD_BYTES + 1);
        doc.value.servers.insert(long, NotifyServerEntry::default());
        doc.save().unwrap();
        assert!(matches!(
            NotifyChoicesFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
