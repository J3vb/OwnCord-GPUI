//! A peer's trusted identity keys (E2E-2): one account can sign in on
//! several devices, each with its own identity key, so a peer is trusted for
//! every key seen for them, up to [`MAX_PINS_PER_USER`].
//!
//! Ported from J3vb/OwnCord (AGPL-3.0) `Client/src/lib/net/identityPins.ts`,
//! including its text form, so pins can be imported from the current client
//! (O-03): one key is the bare base64 key; several are joined with `_`,
//! oldest first; a `-` before a key marks it unacknowledged (accepted for a
//! new device and not yet confirmed by the user).

use crate::IdentityPublicKey;

/// Most keys kept per peer. An unseen key past this is blocked, never
/// evicting an older genuine device key.
pub const MAX_PINS_PER_USER: usize = 5;

const SEPARATOR: char = '_';
const UNACK: char = '-';

/// What adding a verified key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinOutcome {
    /// The key was already trusted.
    Known,
    /// First key for this peer: pinned on first sight.
    FirstSight,
    /// Another device of a pinned peer: added, unacknowledged, and surfaced
    /// to the user (never replaces an older key).
    NewDevice,
    /// The peer already has [`MAX_PINS_PER_USER`] keys: refused.
    CapReached,
}

/// The keys trusted for one `{host}:{userId}`, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinSet {
    // Canonical base64 (standard, padded), oldest first, no duplicates.
    keys: Vec<String>,
    // Parallel to `keys`.
    unacknowledged: Vec<bool>,
}

impl PinSet {
    /// An empty set (an unpinned peer).
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the stored text form. `None` when it is unreadable: the caller
    /// fails closed and treats the peer as unverified.
    pub fn decode(text: &str) -> Option<Self> {
        let mut set = Self::new();
        for part in text.split(SEPARATOR) {
            let (unack, key) = match part.strip_prefix(UNACK) {
                Some(k) => (true, k),
                None => (false, part),
            };
            let canonical = IdentityPublicKey::from_base64(key).ok()?.to_base64();
            if canonical != key {
                return None;
            }
            match set.keys.iter().position(|k| *k == canonical) {
                // A later mention decides the flag, as in the current client.
                Some(i) => set.mark(i, unack),
                None => {
                    set.keys.push(canonical);
                    set.unacknowledged.push(unack);
                }
            }
        }
        (set.keys.len() <= MAX_PINS_PER_USER).then_some(set)
    }

    /// The stored text form.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for (i, (key, unack)) in self.keys.iter().zip(&self.unacknowledged).enumerate() {
            if i > 0 {
                out.push(SEPARATOR);
            }
            if *unack {
                out.push(UNACK);
            }
            out.push_str(key);
        }
        out
    }

    /// No key pinned yet.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Whether `key` is trusted.
    pub fn contains(&self, key: &IdentityPublicKey) -> bool {
        self.position(key).is_some()
    }

    /// Whether `key` is trusted but not yet confirmed by the user.
    pub fn is_unacknowledged(&self, key: &IdentityPublicKey) -> bool {
        self.position(key)
            .is_some_and(|i| self.unacknowledged.get(i) == Some(&true))
    }

    /// The trusted keys with whether the user confirmed each, oldest first.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = (IdentityPublicKey, bool)> {
        self.keys
            .iter()
            .zip(&self.unacknowledged)
            .filter_map(|(key, unack)| Some((IdentityPublicKey::from_base64(key).ok()?, !unack)))
    }

    /// How many keys are trusted.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    fn mark(&mut self, at: usize, unacknowledged: bool) {
        if let Some(flag) = self.unacknowledged.get_mut(at) {
            *flag = unacknowledged;
        }
    }

    fn position(&self, key: &IdentityPublicKey) -> Option<usize> {
        let text = key.to_base64();
        self.keys.iter().position(|k| *k == text)
    }

    /// Adds a key whose announce signature verified (TOFU per key).
    pub fn add_verified(&mut self, key: &IdentityPublicKey) -> PinOutcome {
        if self.contains(key) {
            return PinOutcome::Known;
        }
        if self.keys.len() >= MAX_PINS_PER_USER {
            return PinOutcome::CapReached;
        }
        let first = self.keys.is_empty();
        self.keys.push(key.to_base64());
        self.unacknowledged.push(!first);
        if first {
            PinOutcome::FirstSight
        } else {
            PinOutcome::NewDevice
        }
    }

    /// The user confirmed `key` after comparing safety numbers: it is added
    /// if new and marked acknowledged. A full set makes room, the one case a
    /// key is evicted: the oldest unconfirmed one, else the oldest.
    pub fn confirm(&mut self, key: &IdentityPublicKey) {
        if !self.contains(key) {
            if self.keys.len() >= MAX_PINS_PER_USER {
                let i = self.unacknowledged.iter().position(|u| *u).unwrap_or(0);
                self.keys.remove(i);
                self.unacknowledged.remove(i);
            }
            self.keys.push(key.to_base64());
            self.unacknowledged.push(false);
        }
        self.acknowledge(key);
    }

    /// The user confirmed `key` (no-op if it is not pinned).
    pub fn acknowledge(&mut self, key: &IdentityPublicKey) {
        if let Some(i) = self.position(key) {
            self.mark(i, false);
        }
    }

    /// The user removed `key`.
    pub fn remove(&mut self, key: &IdentityPublicKey) {
        if let Some(i) = self.position(key) {
            self.keys.remove(i);
            self.unacknowledged.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IdentityKey;

    fn key() -> IdentityPublicKey {
        IdentityKey::generate().unwrap().public().clone()
    }

    #[test]
    fn first_sight_then_new_devices_then_cap() {
        let mut set = PinSet::new();
        let keys: Vec<_> = (0..6).map(|_| key()).collect();
        assert_eq!(set.add_verified(&keys[0]), PinOutcome::FirstSight);
        assert!(!set.is_unacknowledged(&keys[0]));
        assert_eq!(set.add_verified(&keys[0]), PinOutcome::Known);
        for k in &keys[1..5] {
            assert_eq!(set.add_verified(k), PinOutcome::NewDevice);
            assert!(set.is_unacknowledged(k));
        }
        assert_eq!(set.add_verified(&keys[5]), PinOutcome::CapReached);
        assert!(!set.contains(&keys[5]));
        assert!(set.contains(&keys[0]), "an old key is never evicted");
        set.acknowledge(&keys[1]);
        assert!(!set.is_unacknowledged(&keys[1]));
        let listed: Vec<_> = set.keys().map(|(k, ok)| (k.to_base64(), ok)).collect();
        let expected: Vec<_> = (0..5).map(|i| (keys[i].to_base64(), i < 2)).collect();
        assert_eq!(listed, expected, "oldest first, two confirmed");
        assert_eq!(set.len(), 5);
        set.remove(&keys[2]);
        assert!(!set.contains(&keys[2]));
        assert_eq!(PinSet::decode(&set.encode()), Some(set.clone()));
        set.add_verified(&keys[2]);
        set.confirm(&keys[5]);
        assert!(set.contains(&keys[5]) && !set.is_unacknowledged(&keys[5]));
        assert!(set.contains(&keys[0]) && set.contains(&keys[1]));
        assert!(
            !set.contains(&keys[3]),
            "a confirmed key past the cap evicts the oldest unconfirmed one"
        );
        for k in [&keys[4], &keys[2]] {
            set.confirm(k);
        }
        let extra = key();
        set.confirm(&extra);
        assert!(set.contains(&extra));
        assert!(!set.contains(&keys[0]), "all confirmed: the oldest goes");
    }

    #[test]
    fn text_form_matches_the_current_client() {
        let (a, b) = (key(), key());
        let (ta, tb) = (a.to_base64(), b.to_base64());
        let one = PinSet::decode(&ta).unwrap();
        assert!(one.contains(&a) && !one.is_unacknowledged(&a));
        assert_eq!(one.encode(), ta);
        let two = PinSet::decode(&format!("{ta}_-{tb}")).unwrap();
        assert!(two.is_unacknowledged(&b));
        assert_eq!(two.encode(), format!("{ta}_-{tb}"));
        // A later plain mention acknowledges, duplicates collapse.
        let dup = PinSet::decode(&format!("-{ta}_{tb}_{ta}")).unwrap();
        assert_eq!(dup.encode(), format!("{ta}_{tb}"));
        for bad in ["", "_", &format!("{ta}__{tb}"), "not-base64!", &ta[..80]] {
            assert_eq!(PinSet::decode(bad), None, "{bad}");
        }
        let six = (0..6)
            .map(|_| key().to_base64())
            .collect::<Vec<_>>()
            .join("_");
        assert_eq!(PinSet::decode(&six), None);
    }
}
