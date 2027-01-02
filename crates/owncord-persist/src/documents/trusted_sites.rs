//! The sites whose links open without asking,
//! `<config>/trusted_sites.json`.
//!
//! Persistence only: `owncord-client` decides what a site is.

use serde::{Deserialize, Serialize};

use crate::document::{Document, Migration};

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

    /// Whether the list and every host are within the caps.
    fn within_bounds(&self) -> bool {
        self.sites.len() <= MAX_TRUSTED_SITES
            && self.sites.iter().all(|s| s.len() <= MAX_TRUSTED_SITE_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::DocFile;
    use crate::error::PersistError;

    #[test]
    fn round_trips_and_refuses_an_oversized_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("trusted_sites.json");
        let mut doc = DocFile::<TrustedSitesFile>::load(&file).unwrap();
        doc.value.sites = vec!["github.com".into()];
        doc.save().unwrap();
        let mut back = DocFile::<TrustedSitesFile>::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        back.value.sites = vec!["a.example".into(); MAX_TRUSTED_SITES + 1];
        back.save().unwrap();
        assert!(matches!(
            DocFile::<TrustedSitesFile>::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
