//! The keys the user trusts for the people they call: listing them,
//! confirming one after comparing safety numbers, and forgetting an old one.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/e2eePeerState.ts`.

use std::fmt;
use std::sync::Arc;

use owncord_crypto::{IdentityPublicKey, PinSet};
use owncord_proto::UserId;
use owncord_voice_api::{PinBook, PinRead, PinWrite};

/// Compare-and-swap rounds before a pin write that keeps conflicting counts
/// as failed.
const WRITE_ATTEMPTS: usize = 3;

/// One key trusted for a person: one of their devices.
#[derive(Clone, PartialEq, Eq)]
pub struct TrustedKey {
    /// The public identity key, base64.
    pub key: Arc<str>,
    /// Its safety number, as the person sees it for themselves.
    pub safety_number: Arc<str>,
    /// The user confirmed it, or it was the first key seen.
    pub confirmed: bool,
}

impl fmt::Debug for TrustedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrustedKey")
            .field("confirmed", &self.confirmed)
            .finish_non_exhaustive()
    }
}

/// What confirming or forgetting a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyChange {
    /// Done and on disk.
    Done,
    /// Done for this run, but the file could not be written: it is asked
    /// again after a restart.
    NotSaved,
    /// Nothing changed: the key is the one in the call, or the only one.
    Kept,
    /// Nothing changed: the keys could not be read or written.
    Failed,
}

/// The keys trusted for `user`, newest first; `None` when they cannot be
/// read.
pub(crate) fn trusted_keys(pins: &dyn PinBook, user: UserId) -> Option<Vec<TrustedKey>> {
    let (set, _) = read(pins, user)?;
    let listed = set.keys().rev().map(|(key, confirmed)| TrustedKey {
        key: Arc::from(key.to_base64()),
        safety_number: Arc::from(key.safety_number().as_str()),
        confirmed,
    });
    Some(listed.collect())
}

/// Trusts exactly `key` for `user`: the key whose safety number the user
/// was shown. With no room for it, the oldest unconfirmed key goes, else
/// the oldest.
pub(crate) fn confirm(pins: &dyn PinBook, user: UserId, key: &str) -> KeyChange {
    let Ok(key) = IdentityPublicKey::from_base64(key) else {
        return KeyChange::Failed;
    };
    change(pins, user, |set| {
        set.confirm(&key);
        true
    })
}

/// Forgets `key` for `user`, unless it is the `in_call` one or the only
/// one: a person without a key would be trusted again on first sight.
pub(crate) fn forget(
    pins: &dyn PinBook,
    user: UserId,
    key: &str,
    in_call: Option<&str>,
) -> KeyChange {
    let Ok(parsed) = IdentityPublicKey::from_base64(key) else {
        return KeyChange::Failed;
    };
    if in_call == Some(key) {
        return KeyChange::Kept;
    }
    change(pins, user, |set| {
        let more = set.len() > 1;
        if more {
            set.remove(&parsed);
        }
        more
    })
}

fn change(
    pins: &dyn PinBook,
    user: UserId,
    mut apply: impl FnMut(&mut PinSet) -> bool,
) -> KeyChange {
    for _ in 0..WRITE_ATTEMPTS {
        let Some((mut set, expected)) = read(pins, user) else {
            return KeyChange::Failed;
        };
        if !apply(&mut set) {
            return KeyChange::Kept;
        }
        let new = set.encode();
        if expected.as_deref() == Some(new.as_str()) {
            return KeyChange::Done;
        }
        match pins.write(user, expected, Arc::from(new)) {
            PinWrite::Stored => return KeyChange::Done,
            PinWrite::Conflict => continue,
            PinWrite::Refused => return KeyChange::Failed,
        }
    }
    KeyChange::Failed
}

fn read(pins: &dyn PinBook, user: UserId) -> Option<(PinSet, Option<Arc<str>>)> {
    match pins.read(user) {
        PinRead::Unavailable => None,
        PinRead::Unpinned => Some((PinSet::new(), None)),
        PinRead::Pinned(text) => PinSet::decode(&text).map(|set| (set, Some(text))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PeerPinStore;
    use owncord_crypto::IdentityKey;

    fn key() -> String {
        IdentityKey::generate().unwrap().public().to_base64()
    }

    fn user() -> UserId {
        UserId::new(3).unwrap()
    }

    fn listed(pins: &dyn PinBook) -> Vec<(String, bool)> {
        trusted_keys(pins, user())
            .unwrap()
            .into_iter()
            .map(|k| (k.key.to_string(), k.confirmed))
            .collect()
    }

    #[test]
    fn a_changed_key_is_confirmed_and_the_old_one_can_go() {
        let pins = PeerPinStore::in_memory().book("a.example");
        let (old, new) = (key(), key());
        assert_eq!(listed(&*pins), []);
        pins.write(user(), None, Arc::from(format!("{old}_-{new}")));
        assert_eq!(
            listed(&*pins),
            [(new.clone(), false), (old.clone(), true)],
            "newest first"
        );

        assert_eq!(confirm(&*pins, user(), &new), KeyChange::Done);
        assert_eq!(listed(&*pins), [(new.clone(), true), (old.clone(), true)]);

        assert_eq!(forget(&*pins, user(), &new, Some(&new)), KeyChange::Kept);
        assert_eq!(forget(&*pins, user(), &old, Some(&new)), KeyChange::Done);
        assert_eq!(forget(&*pins, user(), &new, None), KeyChange::Kept);
        assert_eq!(listed(&*pins), [(new, true)], "never the last key");
    }

    #[test]
    fn a_sixth_key_takes_the_place_of_the_oldest_only_once_confirmed() {
        let pins = PeerPinStore::in_memory().book("a.example");
        let old: Vec<String> = (0..5).map(|_| key()).collect();
        pins.write(user(), None, Arc::from(old.join("_")));
        let new = key();
        assert_eq!(confirm(&*pins, user(), &new), KeyChange::Done);
        let now = listed(&*pins);
        assert_eq!(now.len(), 5);
        assert_eq!(now[0], (new, true));
        assert!(!now.iter().any(|(k, _)| *k == old[0]));
    }

    #[test]
    fn nothing_is_trusted_when_the_saved_keys_cannot_be_read() {
        let pins = PeerPinStore::in_memory().book("a.example");
        pins.write(user(), None, Arc::from("not keys"));
        assert_eq!(trusted_keys(&*pins, user()), None);
        assert_eq!(confirm(&*pins, user(), &key()), KeyChange::Failed);
        assert_eq!(forget(&*pins, user(), &key(), None), KeyChange::Failed);
        let fine = PeerPinStore::in_memory().book("a.example");
        assert_eq!(confirm(&*fine, user(), "not a key"), KeyChange::Failed);
        assert_eq!(trusted_keys(&*fine, user()), Some(Vec::new()));
    }
}
