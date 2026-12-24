//! The TLS pin file document, `<data>/pins.json` (TLS-12, section 11.1).
//!
//! Persistence only: `owncord-transport` decides what a valid pin is and
//! checks each entry when it loads them.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most entries in each map.
pub const MAX_PIN_ENTRIES: usize = 4096;
/// Longest key (a server key) in bytes.
pub const MAX_PIN_KEY_BYTES: usize = 300;
/// Longest value (a colon-hex fingerprint is 95 bytes) in bytes.
pub const MAX_PIN_VALUE_BYTES: usize = 128;

/// Certificate pins and public-CA renewal records, keyed by server key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinFile {
    /// Server key to pinned leaf fingerprint.
    #[serde(default)]
    pub certs: BTreeMap<String, String>,
    /// Server key to the pinned leaf last seen publicly valid (TLS-4).
    #[serde(default)]
    pub web_pki: BTreeMap<String, String>,
}

impl Document for PinFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["certs", "web_pki"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl PinFile {
    /// Whether every map is within the entry and length caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        [&self.certs, &self.web_pki].into_iter().all(|map| {
            map.len() <= MAX_PIN_ENTRIES
                && map
                    .iter()
                    .all(|(k, v)| k.len() <= MAX_PIN_KEY_BYTES && v.len() <= MAX_PIN_VALUE_BYTES)
        })
    }

    /// Loads the pin file, treating an out-of-bounds file as corrupt. A
    /// corrupt file is an error for the user, never an empty store (TLS-12).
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
    fn round_trips_and_stays_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pins.json");
        let mut doc = PinFile::load(&file).unwrap();
        doc.value
            .certs
            .insert("chat.example.org".into(), "ab:cd".into());
        doc.save().unwrap();
        let again = PinFile::load(&file).unwrap();
        assert_eq!(again.value.certs.get("chat.example.org").unwrap(), "ab:cd");
        assert!(owncord_platform::is_owner_only(&file).unwrap());
    }

    #[test]
    fn oversized_entries_are_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pins.json");
        let long = "k".repeat(MAX_PIN_KEY_BYTES + 1);
        let body = format!(r#"{{"version":1,"certs":{{"{long}":"x"}}}}"#);
        std::fs::write(&file, body).unwrap();
        assert!(matches!(
            PinFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
