//! How often the trust in each server was decided anew: its pin was written
//! or removed, or it showed another certificate. A connection is used again
//! only while this count is still the one it was made under (TLS-11, D-580).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// Server key to its count. Only servers that had a pin are in it.
#[derive(Default)]
pub(crate) struct Decisions(Mutex<HashMap<String, u64>>);

impl Decisions {
    /// Notes a decision about `key`.
    pub(crate) fn note(&self, key: &str) {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(key.to_owned()).or_default();
        *count = count.wrapping_add(1);
    }

    /// How many there were about `key`.
    pub(crate) fn count(&self, key: &str) -> u64 {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.get(key).copied().unwrap_or_default()
    }
}
