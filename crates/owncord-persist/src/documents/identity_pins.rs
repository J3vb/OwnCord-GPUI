//! The voice identity pin file document, `<data>/identity_pins.json`
//! (section 11.1, D-51).
//!
//! Persistence only: `owncord-crypto` decides what a pin set is and
//! `owncord-client` keys entries by `{host}:{userId}`. A corrupt file is an
//! error, never an empty store: peers would otherwise be seen for the first
//! time again.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::document::{Document, Migration};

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

    /// Whether the map is within the entry and length caps.
    fn within_bounds(&self) -> bool {
        self.peers.len() <= MAX_IDENTITY_PIN_ENTRIES
            && self.peers.iter().all(|(k, v)| {
                k.len() <= MAX_IDENTITY_PIN_KEY_BYTES && v.len() <= MAX_IDENTITY_PIN_VALUE_BYTES
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::DocFile;
    use crate::error::PersistError;

    #[test]
    fn round_trips_and_refuses_an_oversized_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity_pins.json");
        let mut doc = DocFile::<IdentityPinFile>::load(&file).unwrap();
        assert!(doc.value.peers.is_empty());
        doc.value
            .peers
            .insert("chat.example.com:42".into(), "QUJD".into());
        doc.save().unwrap();
        let back = DocFile::<IdentityPinFile>::load(&file).unwrap();
        assert_eq!(back.value, doc.value);

        let mut big = back;
        big.value
            .peers
            .insert("chat.example.com:43".into(), "A".repeat(513));
        big.save().unwrap();
        assert!(matches!(
            DocFile::<IdentityPinFile>::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
