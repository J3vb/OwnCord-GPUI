//! The keys that sign releases (minisign, Ed25519).
//!
//! A list, so a key can be replaced: a release signed with the old key adds
//! the new one, and a later release drops the old one. They are this app's
//! own keys, never one of the current client's or the server's.

use minisign_verify::PublicKey;

/// The public keys, as `minisign -G` prints them. Empty until the first
/// release is prepared: without a key the updater asks for nothing.
const RELEASE_KEYS: &[&str] = &[];

pub(super) fn release_keys() -> Vec<PublicKey> {
    RELEASE_KEYS
        .iter()
        .filter_map(|key| PublicKey::from_base64(key).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_in_the_list_is_a_key() {
        assert_eq!(release_keys().len(), RELEASE_KEYS.len());
    }
}
