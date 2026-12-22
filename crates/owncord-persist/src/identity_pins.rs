//! The voice identity pin file document, `<data>/identity_pins.json`
//! (section 11.1, D-51).
//!
//! Persistence only: `owncord-crypto` decides what a pin set is and
//! `owncord-client` keys entries by `{host}:{userId}`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most peers kept.
pub const MAX_IDENTITY_PIN_ENTRIES: usize = 16_384;
/// Most peers kept for one server, so that each leaves room for the others.
pub const MAX_IDENTITY_PIN_ENTRIES_PER_SERVER: usize = 2_048;
/// Longest key (`{server key}:{user id}`) in bytes.
pub const MAX_IDENTITY_PIN_KEY_BYTES: usize = 330;
/// Longest value: five base64 P-256 points, their markers and separators.
pub const MAX_IDENTITY_PIN_VALUE_BYTES: usize = 512;

/// Peers' pinned identity keys, keyed by `{host}:{userId}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityPinFile {
    /// Peer key to its pin set text.
    #[serde(default)]
    pub peers: BTreeMap<String, String>,
}

impl Document for IdentityPinFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["peers"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl IdentityPinFile {
    /// Whether the map is within the entry and length caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        self.peers.len() <= MAX_IDENTITY_PIN_ENTRIES
            && self.peers.iter().all(|(k, v)| {
                k.len() <= MAX_IDENTITY_PIN_KEY_BYTES && v.len() <= MAX_IDENTITY_PIN_VALUE_BYTES
            })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt. A corrupt
    /// file is an error, never an empty store: peers would otherwise be
    /// seen for the first time again.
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
    fn round_trips_and_refuses_an_oversized_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity_pins.json");
        let mut doc = IdentityPinFile::load(&file).unwrap();
        assert!(doc.value.peers.is_empty());
        doc.value
            .peers
            .insert("chat.example.com:42".into(), "QUJD".into());
        doc.save().unwrap();
        let back = IdentityPinFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);

        let mut big = back;
        big.value
            .peers
            .insert("chat.example.com:43".into(), "A".repeat(513));
        big.save().unwrap();
        assert!(matches!(
            IdentityPinFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
