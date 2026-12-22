//! How the user left the window, `<config>/layout.json` (section 11.1): the
//! folded sidebar groups of each server.
//!
//! Persistence only; the view models decide what a value does. A group is
//! kept under the id the channel tree gives it, which no rename changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most servers with a saved layout.
pub const MAX_LAYOUT_SERVERS: usize = 256;
/// Most folded groups kept per server.
pub const MAX_LAYOUT_GROUPS: usize = 2_000;
/// Longest server key or group id in bytes.
pub const MAX_LAYOUT_FIELD_BYTES: usize = 1_024;

/// The layout of one server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLayout {
    /// The folded groups, by group id.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub folded: BTreeSet<String>,
}

/// Every server's layout, by server key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutFile {
    /// The layouts.
    #[serde(default)]
    pub servers: BTreeMap<String, ServerLayout>,
}

impl Document for LayoutFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["servers"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl LayoutFile {
    /// Whether the file is within its caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        let fits = |s: &String| !s.is_empty() && s.len() <= MAX_LAYOUT_FIELD_BYTES;
        self.servers.len() <= MAX_LAYOUT_SERVERS
            && self.servers.iter().all(|(key, s)| {
                fits(key) && s.folded.len() <= MAX_LAYOUT_GROUPS && s.folded.iter().all(fits)
            })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file holds no layout.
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
        let file = dir.path().join("layout.json");
        let mut doc = LayoutFile::load(&file).unwrap();
        assert!(doc.value.servers.is_empty());
        let folded = BTreeSet::from(["cat:7".to_owned(), "voice".to_owned()]);
        doc.value
            .servers
            .insert("chat.example".into(), ServerLayout { folded });
        doc.save().unwrap();
        assert_eq!(LayoutFile::load(&file).unwrap().value, doc.value);

        let long = "k".repeat(MAX_LAYOUT_FIELD_BYTES + 1);
        doc.value.servers.insert(long, ServerLayout::default());
        doc.save().unwrap();
        assert!(matches!(
            LayoutFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
