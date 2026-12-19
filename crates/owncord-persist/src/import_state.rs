//! Whether the one-time import from the current client was answered,
//! `<config>/import.json` (section 11.4).
//!
//! Persistence only: `owncord-client` decides when to offer the import.

use serde::{Deserialize, Serialize};

use crate::document::{Document, Migration};

/// The import answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportStateFile {
    /// Unix seconds when the user imported or chose Not now; the first-run
    /// offer is not shown again after that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
}

impl Document for ImportStateFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["answered_at"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocFile;

    #[test]
    fn round_trips_and_a_missing_file_is_unanswered() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("import.json");
        let mut doc = DocFile::<ImportStateFile>::load(&file).unwrap();
        assert_eq!(doc.value.answered_at, None);
        doc.value.answered_at = Some(1_800_000_000);
        doc.save().unwrap();
        let again = DocFile::<ImportStateFile>::load(&file).unwrap();
        assert_eq!(again.value.answered_at, Some(1_800_000_000));
        assert!(owncord_platform::is_owner_only(&file).unwrap());
    }
}
