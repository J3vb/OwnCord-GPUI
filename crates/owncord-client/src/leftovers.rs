//! Accounts whose secrets or folders are still to be removed from this PC.
//!
//! An account gets on the list in the same change that logs it out, that
//! replaces it as the remembered one or that takes its server off the saved
//! list, so before anything is removed, and leaves it once all of it is
//! gone. "There is no keychain now" is not "gone": the account may have been
//! remembered in a run that had one. The list outlives the server's entry;
//! `flow::removals` works it off.

use owncord_persist::{LeftoverEntry, MAX_LEFTOVERS, MAX_PROFILE_FIELD_BYTES};
use owncord_proto::UserId;

use crate::profiles::{ProfileStore, SavedServer};

/// The parts of what this PC keeps for an account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts {
    /// The token and the remembered password.
    pub login: bool,
    /// The account's folders and the key of its unsent text.
    pub data: bool,
    /// The voice identity key.
    pub identity: bool,
}

impl Parts {
    /// What Remember password keeps.
    pub const LOGIN: Self = Self {
        login: true,
        data: false,
        identity: false,
    };
    /// What a log out takes: all but the voice identity (KEY-6).
    pub const SIGN_IN: Self = Self {
        login: true,
        data: true,
        identity: false,
    };
    /// Everything, for a server or an account that goes.
    pub const ALL: Self = Self {
        login: true,
        data: true,
        identity: true,
    };

    /// All but the login, which is only there when the account was
    /// `remembered`.
    pub(crate) fn and_login(self, remembered: bool) -> Self {
        Self {
            login: remembered,
            ..self
        }
    }

    fn with(self, more: Self) -> Self {
        Self {
            login: self.login || more.login,
            data: self.data || more.data,
            identity: self.identity || more.identity,
        }
    }

    fn without(self, gone: Self) -> Self {
        Self {
            login: self.login && !gone.login,
            data: self.data && !gone.data,
            identity: self.identity && !gone.identity,
        }
    }
}

/// What is still to be removed of one account at one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// The server's key.
    pub key: String,
    /// The account.
    pub user: UserId,
    /// What is left of it.
    pub parts: Parts,
}

/// The list, the oldest first.
#[derive(Debug, Default)]
pub(crate) struct Leftovers(Vec<Leftover>);

impl Leftovers {
    /// The list of a file. An account that is `remembered` has nothing to
    /// remove: a version that does not know the list signed it in.
    pub(crate) fn from_file(entries: Vec<LeftoverEntry>, remembered: &[SavedServer]) -> Self {
        let mut list = Self::default();
        for e in entries {
            let parts = Parts {
                login: e.login,
                data: e.data,
                identity: e.identity,
            };
            if let Some(user) = UserId::new(e.user)
                && !is_remembered(remembered, &e.key, user)
            {
                list.add(&e.key, user, parts);
            }
        }
        list
    }

    pub(crate) fn to_file(&self) -> Vec<LeftoverEntry> {
        let entry = |l: &Leftover| LeftoverEntry {
            key: l.key.clone(),
            user: l.user.get(),
            login: l.parts.login,
            data: l.parts.data,
            identity: l.parts.identity,
        };
        self.0.iter().map(entry).collect()
    }

    pub(crate) fn add(&mut self, key: &str, user: UserId, parts: Parts) {
        if let Some(known) = self.find(key, user) {
            known.parts = known.parts.with(parts);
        } else if parts != Parts::default() && key.len() <= MAX_PROFILE_FIELD_BYTES {
            if self.0.len() >= MAX_LEFTOVERS {
                tracing::warn!("too many accounts to remove: the oldest is let go");
                self.0.remove(0);
            }
            self.0.push(Leftover {
                key: key.to_owned(),
                user,
                parts,
            });
        }
    }

    /// Takes `parts` of an account off the list.
    pub(crate) fn drop_parts(&mut self, key: &str, user: UserId, parts: Parts) {
        if let Some(known) = self.find(key, user) {
            known.parts = known.parts.without(parts);
        }
        self.0.retain(|l| l.parts != Parts::default());
    }

    /// Adds every account of `server`, which leaves the saved list.
    pub(crate) fn add_server(&mut self, server: &SavedServer) {
        for &user in server.accounts.iter().chain(&server.remembered) {
            let parts = Parts::ALL.and_login(server.remembered == Some(user));
            self.add(&server.key, user, parts);
        }
        for left in self.0.iter_mut().filter(|l| l.key == server.key) {
            left.parts = left.parts.with(Parts::ALL.and_login(false));
        }
    }

    fn find(&mut self, key: &str, user: UserId) -> Option<&mut Leftover> {
        (self.0.iter_mut()).find(|l| l.user == user && l.key == key)
    }
}

/// Whether `user` is the account remembered for the server `key`.
fn is_remembered(servers: &[SavedServer], key: &str, user: UserId) -> bool {
    (servers.iter()).any(|s| s.remembered == Some(user) && s.key == key)
}

impl ProfileStore {
    /// What is still to be removed from this PC, the oldest first.
    #[must_use]
    pub fn leftovers(&self) -> Vec<Leftover> {
        self.read().leftovers.0.clone()
    }

    /// What is still to be removed of `user` at the server `key`.
    #[must_use]
    pub fn left_of(&self, key: &str, user: UserId) -> Option<Parts> {
        (self.read().leftovers.0.iter())
            .find(|l| l.user == user && l.key == key)
            .map(|l| l.parts)
    }

    /// Notes that `parts` of `user` at the server `key` are still to be
    /// removed; nothing of an account that is remembered.
    pub fn leave(&self, key: &str, user: UserId, parts: Parts) {
        self.update_saved(|saved| {
            if !is_remembered(&saved.servers, key, user) {
                saved.leftovers.add(key, user, parts);
            }
        });
    }

    /// `parts` of `user` at the server `key` are gone from this PC.
    pub fn removed(&self, key: &str, user: UserId, parts: Parts) {
        self.update_saved(|saved| saved.leftovers.drop_parts(key, user, parts));
    }

    /// `user` logs out of the server `key`: it is not remembered any more,
    /// and what a log out takes is to be removed.
    pub fn log_out(&self, key: &str, user: UserId) {
        self.update_saved(|saved| {
            let was = is_remembered(&saved.servers, key, user);
            if let Some(entry) = saved.servers.iter_mut().find(|s| was && s.key == key) {
                entry.remembered = None;
                entry.session_only = false;
                entry.auto_login = false;
            }
            let parts = Parts::SIGN_IN.and_login(was);
            saved.leftovers.add(key, user, parts);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use owncord_persist::{Document, ProfileFile};

    use super::*;
    use crate::profiles::ProfileSink;

    const KEY: &str = "a.example.org";

    fn id(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn signed_in(store: &ProfileStore, user: UserId, remember: bool) {
        store.remember(KEY, KEY, "u", Some(user), 0).unwrap();
        store
            .set_login(KEY, remember.then_some(user), false)
            .unwrap();
    }

    #[derive(Default)]
    struct Disk(Mutex<ProfileFile>);

    impl ProfileSink for Disk {
        fn profiles_changed(&self, file: ProfileFile) {
            assert!(file.within_bounds());
            *self.0.lock().unwrap() = file;
        }
    }

    /// A server that leaves the list names its accounts in the same write,
    /// also when its address is changed to another server's.
    #[test]
    fn a_server_leaves_its_accounts_behind_in_one_write() {
        let disk = Arc::new(Disk::default());
        let store = ProfileStore::new(Some(disk.clone()));
        signed_in(&store, id(1), false);
        signed_in(&store, id(2), true);
        store.log_out(KEY, id(1));
        store.forget(KEY).unwrap();
        let file = disk.0.lock().unwrap().clone();
        assert!(file.servers.is_empty());
        let again = ProfileStore::from_file(file, None);
        assert_eq!(again.leftovers().len(), 2);
        assert_eq!(again.left_of(KEY, id(1)), Some(Parts::ALL.and_login(false)));
        assert_eq!(again.left_of(KEY, id(2)), Some(Parts::ALL));

        signed_in(&again, id(3), true);
        again.edit(KEY, "", "b.example.org").unwrap();
        assert_eq!(again.left_of(KEY, id(3)), Some(Parts::ALL));
    }

    /// Edge case: a server is removed, added again and signed in to with the
    /// same account while its removal still waits. What the new sign-in uses
    /// is not to be removed any more; a login saved before is, until the
    /// account is remembered.
    #[test]
    fn a_new_sign_in_takes_back_what_it_uses() {
        let store = ProfileStore::new(None);
        signed_in(&store, id(1), true);
        store.forget(KEY).unwrap();
        signed_in(&store, id(1), false);
        assert_eq!(store.left_of(KEY, id(1)), Some(Parts::LOGIN));
        signed_in(&store, id(1), true);
        assert!(store.leftovers().is_empty());
        store.leave(KEY, id(1), Parts::ALL);
        assert!(store.leftovers().is_empty(), "it is remembered");
    }

    #[test]
    fn a_part_goes_when_it_is_removed_and_the_account_with_the_last() {
        let store = ProfileStore::new(None);
        signed_in(&store, id(1), true);
        store.log_out(KEY, id(1));
        let server = store.list().remove(0);
        assert_eq!((server.remembered, server.accounts), (None, vec![id(1)]));
        assert_eq!(store.left_of(KEY, id(1)), Some(Parts::SIGN_IN));
        store.removed(KEY, id(1), Parts::LOGIN);
        let data = Parts::SIGN_IN.and_login(false);
        assert_eq!(store.left_of(KEY, id(1)), Some(data));
        store.removed(KEY, id(1), Parts::ALL);
        assert!(store.leftovers().is_empty());
    }

    /// The marks of an older file count, and an account that an older version
    /// signed in to since is left alone.
    #[test]
    fn an_older_file_loads_with_its_marks() {
        let old = r#"{"servers":[{"key":"a","address":"a","accounts":[7,8],"remembered":8,"unremoved":[7]}],
            "leftovers":[{"key":"a","user":8,"login":true},{"key":"b","user":0,"data":true}]}"#;
        let store = ProfileStore::from_file(serde_json::from_str(old).unwrap(), None);
        assert_eq!(store.left_of("a", id(7)), Some(Parts::SIGN_IN));
        assert_eq!(store.leftovers().len(), 1);
        assert!(store.to_file().servers[0].unremoved.is_empty());
    }

    #[test]
    fn the_list_stays_within_its_cap() {
        let disk = Arc::new(Disk::default());
        let store = ProfileStore::new(Some(disk.clone()));
        for n in 1..=i64::try_from(MAX_LEFTOVERS).unwrap() + 1 {
            store.leave(KEY, id(n), Parts::LOGIN);
        }
        let left = store.leftovers();
        assert_eq!((left.len(), left[0].user), (MAX_LEFTOVERS, id(2)));
        store.leave(&"k".repeat(MAX_PROFILE_FIELD_BYTES + 1), id(1), Parts::ALL);
        assert_eq!(store.leftovers(), left);
        assert_eq!(disk.0.lock().unwrap().leftovers.len(), MAX_LEFTOVERS);
    }
}
