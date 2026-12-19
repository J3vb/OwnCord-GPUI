//! The settings document, `<config>/settings.json` (section 10.6, 11.1).
//!
//! Persistence only: `owncord-client`'s settings registry decides what a key
//! means and which values are valid. Each scope is a JSON object of setting
//! key to value; values this build cannot read are kept as they are. Holds
//! no secret.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most entries in one scope.
pub const MAX_SETTINGS_ENTRIES: usize = 1024;
/// Longest setting key in bytes.
pub const MAX_SETTINGS_KEY_BYTES: usize = 128;

/// The saved settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsFile {
    /// Settings that apply everywhere: key to value. Only values the user
    /// changed are here; a missing key is its default.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub global: Map<String, Value>,
}

impl Document for SettingsFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["global"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl SettingsFile {
    /// Whether the entry count and key lengths are within the caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        self.global.len() <= MAX_SETTINGS_ENTRIES
            && self
                .global
                .keys()
                .all(|k| !k.is_empty() && k.len() <= MAX_SETTINGS_KEY_BYTES)
    }

    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file is the default (every setting at its default).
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
    fn round_trips_and_keeps_unknown_top_level_keys() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, r#"{"version":1,"later":{"a":1}}"#).unwrap();
        let mut doc = SettingsFile::load(&file).unwrap();
        assert!(doc.value.global.is_empty());
        doc.value
            .global
            .insert("appearance.theme".into(), Value::from("midnight"));
        doc.save().unwrap();
        let again = SettingsFile::load(&file).unwrap();
        assert_eq!(
            again.value.global.get("appearance.theme"),
            Some(&Value::from("midnight"))
        );
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(raw.contains("\"later\""), "unknown keys are kept");
        assert!(owncord_platform::is_owner_only(&file).unwrap());
    }

    #[test]
    fn an_oversized_key_or_too_many_entries_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let write = |global: Map<String, Value>| {
            let doc = serde_json::json!({ "version": 1, "global": global });
            std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
        };
        write(
            [("k".repeat(MAX_SETTINGS_KEY_BYTES + 1), Value::Bool(true))]
                .into_iter()
                .collect(),
        );
        assert!(matches!(
            SettingsFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
        write(
            (0..=MAX_SETTINGS_ENTRIES)
                .map(|i| (format!("k{i}"), Value::Bool(true)))
                .collect(),
        );
        assert!(matches!(
            SettingsFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
