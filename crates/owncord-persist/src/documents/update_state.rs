//! What the updater must remember, `<data>/update_state.json` (section 13).
//!
//! Not disposable: `channels` keeps an older release from being offered
//! again, so a file that cannot be read stops the updater instead of
//! starting over. Persistence only: `owncord-client` decides.
//!
//! A later version of the app may be followed by one with older code, which
//! must still read and write this file: add optional fields, and do not raise
//! [`Document::VERSION`].

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most channels remembered.
pub const MAX_UPDATE_CHANNELS: usize = 8;
/// Longest channel name and install id in bytes.
pub const MAX_UPDATE_FIELD_BYTES: usize = 64;

/// The newest manifest accepted on a channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenManifest {
    /// Its sequence, the highest ever accepted.
    pub sequence: u64,
    /// Its end date in Unix seconds: past it, something newer should have
    /// arrived.
    pub expires: i64,
}

/// The updater's memory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStateFile {
    /// Per channel, the newest manifest accepted.
    #[serde(default)]
    pub channels: BTreeMap<String, SeenManifest>,
    /// A random id of this install, for staged rollouts only. It never
    /// leaves this PC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_id: Option<String>,
    /// When the first check of this install failed, in Unix seconds, for as
    /// long as no manifest was accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asking_since: Option<i64>,
}

impl Document for UpdateStateFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["channels", "install_id", "asking_since"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl UpdateStateFile {
    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file is a new install.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        let doc = DocFile::<Self>::load(path)?;
        let state = &doc.value;
        let ok = state.channels.len() <= MAX_UPDATE_CHANNELS
            && state
                .channels
                .keys()
                .chain(&state.install_id)
                .all(|f| f.len() <= MAX_UPDATE_FIELD_BYTES);
        if ok {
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
    fn round_trips_and_a_missing_file_is_a_new_install() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update_state.json");
        let mut doc = UpdateStateFile::load(&file).unwrap();
        assert_eq!(doc.value, UpdateStateFile::default());
        let seen = SeenManifest {
            sequence: 7,
            expires: 1_800_000_000,
        };
        doc.value.channels.insert("stable".into(), seen);
        doc.value.install_id = Some("ab".into());
        doc.save().unwrap();
        let again = UpdateStateFile::load(&file).unwrap();
        assert_eq!(again.value, doc.value);
        assert!(owncord_platform::is_owner_only(&file).unwrap());
    }

    #[test]
    fn a_damaged_or_oversized_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update_state.json");
        let many: BTreeMap<String, SeenManifest> = (0..9)
            .map(|n| (n.to_string(), SeenManifest::default()))
            .collect();
        for bad in [
            "{trunc".to_owned(),
            r#"{"version":1,"channels":{"stable":{"sequence":-1,"expires":0}}}"#.to_owned(),
            format!(
                r#"{{"version":1,"channels":{}}}"#,
                serde_json::to_string(&many).unwrap()
            ),
            format!(r#"{{"version":1,"install_id":"{}"}}"#, "a".repeat(65)),
        ] {
            std::fs::write(&file, &bad).unwrap();
            let got = UpdateStateFile::load(&file);
            assert!(matches!(got, Err(PersistError::Corrupt { .. })), "{bad}");
        }
    }
}
