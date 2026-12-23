//! The sites whose links open without asking,
//! `<config>/trusted_sites.json`.
//!
//! Persistence only: `owncord-client` decides what a site is.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most sites kept, as in the current client.
pub const MAX_TRUSTED_SITES: usize = 200;
/// Longest host in bytes: the longest name DNS allows.
pub const MAX_TRUSTED_SITE_BYTES: usize = 253;

/// The trusted hosts, the one trusted longest ago first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedSitesFile {
    /// Hosts in lower case and ASCII.
    #[serde(default)]
    pub sites: Vec<String>,
}

impl Document for TrustedSitesFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["sites"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl TrustedSitesFile {
    /// Loads the file, treating an out-of-bounds file as corrupt.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        let doc = DocFile::<Self>::load(path)?;
        let sites = &doc.value.sites;
        if sites.len() <= MAX_TRUSTED_SITES
            && sites.iter().all(|s| s.len() <= MAX_TRUSTED_SITE_BYTES)
        {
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
        let file = dir.path().join("trusted_sites.json");
        let mut doc = TrustedSitesFile::load(&file).unwrap();
        doc.value.sites = vec!["github.com".into()];
        doc.save().unwrap();
        let mut back = TrustedSitesFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        back.value.sites = vec!["a.example".into(); MAX_TRUSTED_SITES + 1];
        back.save().unwrap();
        assert!(matches!(
            TrustedSitesFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
