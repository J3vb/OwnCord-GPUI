//! What is still to be removed from this PC, kept in `profiles.json` beside
//! the saved servers: an account that was logged out of, or that left with
//! its server, is named here until its secrets and folders are gone. In the
//! same file, so a server never leaves the list without them.
//!
//! Names accounts only; it holds no secret (KEY-3).

use serde::{Deserialize, Serialize};

use crate::profiles::MAX_PROFILE_FIELD_BYTES;

/// Most accounts named.
pub const MAX_LEFTOVERS: usize = 256;

/// What is left of one account at one server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftoverEntry {
    /// The server key (`ServerKey`).
    pub key: String,
    /// The user id.
    pub user: i64,
    /// The token and the remembered password.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub login: bool,
    /// The account's folders and the key of its unsent text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub data: bool,
    /// The voice identity key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identity: bool,
}

/// Whether the list is within the entry and length caps.
pub(crate) fn within_bounds(list: &[LeftoverEntry]) -> bool {
    list.len() <= MAX_LEFTOVERS
        && (list.iter()).all(|l| !l.key.is_empty() && l.key.len() <= MAX_PROFILE_FIELD_BYTES)
}
