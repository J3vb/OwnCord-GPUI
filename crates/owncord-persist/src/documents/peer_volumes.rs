//! The saved call volumes, `<config>/peer_volumes.json`: how loud this
//! device plays each person and their music, per server (user ids are per
//! server).
//!
//! Persistence only: `owncord-client` decides what a volume means.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most servers kept.
pub const MAX_VOLUME_SERVERS: usize = 256;
/// Most people kept per server.
pub const MAX_VOLUMES_PER_SERVER: usize = 1_024;
/// Longest server key in bytes.
pub const MAX_VOLUME_SERVER_KEY_BYTES: usize = 330;

/// One person's volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedVolume {
    /// The user id on that server.
    pub user: i64,
    /// In percent.
    pub percent: u16,
    /// Muted on this device; the volume is kept for the unmute.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
}

/// Server key to its people; the least recently set comes first.
pub type SavedVolumes = BTreeMap<String, Vec<SavedVolume>>;

/// The volumes that differ from the default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerVolumeFile {
    /// How loud each person plays.
    #[serde(default)]
    pub servers: SavedVolumes,
    /// How loud the music they share plays.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub music: SavedVolumes,
    /// Server key to the people whose shared screens are muted, by user id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub muted_streams: BTreeMap<String, Vec<i64>>,
}

impl Document for PeerVolumeFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["servers", "music", "muted_streams"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl PeerVolumeFile {
    /// Whether the lists are within the caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        fn fits<T>(servers: &BTreeMap<String, Vec<T>>) -> bool {
            servers.len() <= MAX_VOLUME_SERVERS
                && servers.iter().all(|(k, v)| {
                    k.len() <= MAX_VOLUME_SERVER_KEY_BYTES && v.len() <= MAX_VOLUMES_PER_SERVER
                })
        }
        fits(&self.servers) && fits(&self.music) && fits(&self.muted_streams)
    }

    /// Loads the file, treating an out-of-bounds file as corrupt.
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
    fn round_trips_and_refuses_an_oversized_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peer_volumes.json");
        let mut doc = PeerVolumeFile::load(&file).unwrap();
        assert!(doc.value.servers.is_empty());
        let one = |user| SavedVolume {
            user,
            percent: 40,
            muted: user == 3,
        };
        doc.value
            .servers
            .insert("chat.example.com".into(), vec![one(7), one(3)]);
        doc.save().unwrap();
        // A file from before the mute was saved reads as not muted.
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.matches("muted").count(), 1, "{text}");
        // So does one from before music had volumes of its own.
        assert!(!text.contains("music"), "{text}");
        let mut back = PeerVolumeFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        back.value.music.insert("b".into(), vec![one(7)]);
        back.value.muted_streams.insert("b".into(), vec![7]);
        back.save().unwrap();
        let mut back = PeerVolumeFile::load(&file).unwrap();
        assert_eq!(back.value.music["b"], [one(7)]);
        assert_eq!(back.value.muted_streams["b"], [7]);
        back.value
            .servers
            .insert("b".into(), (0..=1_024).map(one).collect());
        back.save().unwrap();
        assert!(matches!(
            PeerVolumeFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
