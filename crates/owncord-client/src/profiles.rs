//! The saved-server list (section 4.9): what the sign-in screen offers to
//! pick from. In memory, read without I/O, persisted through an injected
//! [`ProfileSink`] the same way pins are (TLS-13). Holds no secret (KEY-3).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use owncord_persist::{
    MAX_PROFILE_ACCOUNTS, MAX_PROFILE_FIELD_BYTES, MAX_PROFILES, ProfileEntry, ProfileFile,
};
use owncord_proto::UserId;
use owncord_transport::{AddrPolicy, ServerAddr, typed_address};

/// Whether content from other sites loads on a server (UI-21, D-210).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalChoice {
    /// Load it without asking.
    Auto,
    /// Ask for each item.
    Ask,
}

impl ExternalChoice {
    /// The value the profile file stores.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ask => "ask",
        }
    }

    /// The choice a stored value names; anything else is unset.
    #[must_use]
    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "auto" => Some(Self::Auto),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }
}

/// One saved server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedServer {
    /// The server key: one entry per server.
    pub key: String,
    /// The address as the user typed it, put back in the form on pick.
    pub address: String,
    /// The name shown in the list.
    pub name: String,
    /// The last username signed in with.
    pub username: String,
    /// Unix seconds of the last sign-in.
    pub last_connected: Option<i64>,
    /// The accounts that signed in here, oldest first; removing the server
    /// clears their keychain entries.
    pub accounts: Vec<UserId>,
    /// Accounts whose sign-in is still to be removed from the keychain.
    pub unremoved: Vec<UserId>,
    /// The account whose sign-in the keychain keeps here, if any: its
    /// session, and its password unless `session_only`.
    pub remembered: Option<UserId>,
    /// Only the session of `remembered` is kept, for Auto connect without
    /// Remember password.
    pub session_only: bool,
    /// Sign in with what is kept at launch.
    pub auto_login: bool,
    /// Content from other sites on this server; `None` until the user
    /// chooses.
    pub external_content: Option<ExternalChoice>,
    /// The name the server gives itself; empty until it was heard.
    pub own_name: String,
    /// The hash of the server's icon, when it has one.
    pub icon: Option<String>,
    /// The protocol epoch the server last said it speaks, and since when
    /// (Unix seconds); `None` until it was heard.
    pub epoch: Option<(u32, i64)>,
}

impl SavedServer {
    /// A server nobody signed in to yet.
    fn new(key: &str, address: &str, name: &str) -> Self {
        Self {
            key: key.to_owned(),
            address: address.to_owned(),
            name: name.to_owned(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
            unremoved: Vec::new(),
            remembered: None,
            session_only: false,
            auto_login: false,
            external_content: None,
            own_name: String::new(),
            icon: None,
            epoch: None,
        }
    }

    /// The account whose password is remembered here, if any.
    #[must_use]
    pub fn password_of(&self) -> Option<UserId> {
        self.remembered.filter(|_| !self.session_only)
    }

    /// The name the user gave the server, if any.
    #[must_use]
    pub fn given_name(&self) -> Option<&str> {
        let none = ["", &self.key, &self.address].contains(&self.name.as_str());
        (!none).then_some(self.name.as_str())
    }

    /// The name shown: the one the user gave, else the server's own, else
    /// its key.
    #[must_use]
    pub fn shown_name(&self) -> &str {
        if let Some(name) = self.given_name() {
            name
        } else if !self.own_name.is_empty() {
            &self.own_name
        } else {
            &self.key
        }
    }
}

impl From<ProfileEntry> for SavedServer {
    fn from(e: ProfileEntry) -> Self {
        Self {
            key: e.key,
            address: e.address,
            name: e.name,
            username: e.username,
            last_connected: e.last_connected,
            accounts: e.accounts.into_iter().filter_map(UserId::new).collect(),
            unremoved: e.unremoved.into_iter().filter_map(UserId::new).collect(),
            remembered: e.remembered.and_then(UserId::new),
            session_only: e.session_only,
            auto_login: e.auto_login && e.remembered.and_then(UserId::new).is_some(),
            external_content: e
                .external_content
                .as_deref()
                .and_then(ExternalChoice::parse),
            own_name: e.own_name,
            icon: e.icon.filter(|h| icon_hash_ok(h)),
            epoch: e.last_known_epoch.map(|n| (n, e.epoch_since.unwrap_or(0))),
        }
    }
}

impl From<&SavedServer> for ProfileEntry {
    fn from(s: &SavedServer) -> Self {
        Self {
            key: s.key.clone(),
            address: s.address.clone(),
            name: s.name.clone(),
            username: s.username.clone(),
            last_connected: s.last_connected,
            accounts: s.accounts.iter().map(|u| u.get()).collect(),
            unremoved: s.unremoved.iter().map(|u| u.get()).collect(),
            remembered: s.remembered.map(UserId::get),
            session_only: s.session_only,
            auto_login: s.auto_login,
            external_content: s.external_content.map(|c| c.as_str().to_owned()),
            own_name: s.own_name.clone(),
            icon: s.icon.clone(),
            last_known_epoch: s.epoch.map(|(n, _)| n),
            epoch_since: s.epoch.map(|(_, at)| at),
        }
    }
}

/// Whether `hash` is an icon hash: 16 lower-case hex digits.
fn icon_hash_ok(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Receives the full list after every change, to queue a disk write.
/// Called with the store's write lock held, so lists arrive in order; it
/// must not block or call back into the store.
pub trait ProfileSink: Send + Sync + 'static {
    /// The list changed; `servers` is the new full list.
    fn profiles_changed(&self, servers: &[SavedServer]);
}

/// Why a list change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProfileError {
    /// The list holds [`MAX_PROFILES`] servers.
    #[error("too many saved servers")]
    Full,
    /// A field is empty where it may not be, or too long.
    #[error("a saved-server field is empty or too long")]
    Invalid,
    /// The address does not parse.
    #[error("not a server address")]
    Address,
    /// The server is already in the list.
    #[error("the server is already saved")]
    Duplicate,
}

/// What [`ProfileStore::import`] did, in servers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileImport {
    /// Servers added.
    pub added: usize,
    /// Keys of the servers added, in list order.
    pub added_keys: Vec<String>,
    /// Servers already in the list: their entry stayed.
    pub kept: usize,
    /// Malformed entries, or no room left.
    pub skipped: usize,
}

/// The saved servers.
pub struct ProfileStore {
    servers: RwLock<Vec<SavedServer>>,
    sink: Option<Arc<dyn ProfileSink>>,
    /// A number per entry, new each time a server enters the list, so state
    /// kept elsewhere for a server can tell a server forgotten and saved
    /// again from the one it knew. Not stored.
    incarnations: Mutex<Incarnations>,
}

#[derive(Default)]
struct Incarnations {
    next: u64,
    by_key: HashMap<String, u64>,
}

impl Incarnations {
    fn follow(&mut self, list: &[SavedServer]) {
        self.by_key.retain(|k, _| list.iter().any(|s| &s.key == k));
        for s in list {
            if !self.by_key.contains_key(&s.key) {
                self.next += 1;
                self.by_key.insert(s.key.clone(), self.next);
            }
        }
    }
}

impl fmt::Debug for ProfileStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileStore")
            .field("len", &self.read().len())
            .field("has_sink", &self.sink.is_some())
            .finish()
    }
}

/// The key of a typed address, and the address as the list keeps it.
fn keyed(typed: &str) -> Result<(String, String), ProfileError> {
    let policy = AddrPolicy::default();
    let address = typed_address(typed, policy).map_err(|_| ProfileError::Address)?;
    let parsed = ServerAddr::parse(&address, policy).map_err(|_| ProfileError::Address)?;
    Ok((parsed.key().as_str().to_owned(), address))
}

fn field_ok(s: &str) -> bool {
    s.len() <= MAX_PROFILE_FIELD_BYTES
}

impl ProfileStore {
    /// An empty list.
    #[must_use]
    pub fn new(sink: Option<Arc<dyn ProfileSink>>) -> Self {
        Self {
            servers: RwLock::new(Vec::new()),
            sink,
            incarnations: Mutex::default(),
        }
    }

    /// The list loaded from `file` (already checked by
    /// [`ProfileFile::load`]).
    #[must_use]
    pub fn from_file(file: ProfileFile, sink: Option<Arc<dyn ProfileSink>>) -> Self {
        let servers: Vec<SavedServer> = file.servers.into_iter().map(SavedServer::from).collect();
        let mut incarnations = Incarnations::default();
        incarnations.follow(&servers);
        Self {
            servers: RwLock::new(servers),
            sink,
            incarnations: Mutex::new(incarnations),
        }
    }

    /// The list as the document stores it.
    #[must_use]
    pub fn to_file(servers: &[SavedServer]) -> ProfileFile {
        ProfileFile {
            servers: servers.iter().map(ProfileEntry::from).collect(),
        }
    }

    /// The saved servers in list order.
    #[must_use]
    pub fn list(&self) -> Vec<SavedServer> {
        self.read().clone()
    }

    /// Adds a server by hand (the Add server dialog) at the end of the
    /// list. Returns its key.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Address`], [`ProfileError::Duplicate`],
    /// [`ProfileError::Full`] or [`ProfileError::Invalid`].
    pub fn add(&self, name: &str, address: &str) -> Result<String, ProfileError> {
        let (key, address) = keyed(address)?;
        let name = match name.trim() {
            "" => key.as_str(),
            n => n,
        };
        if ![name, address.as_str()].iter().all(|f| field_ok(f)) {
            return Err(ProfileError::Invalid);
        }
        self.update(|list| {
            if list.iter().any(|e| e.key == key) {
                return Err(ProfileError::Duplicate);
            }
            if list.len() >= MAX_PROFILES {
                return Err(ProfileError::Full);
            }
            list.push(SavedServer::new(&key, &address, name));
            Ok(())
        })?;
        Ok(key)
    }

    /// Changes the name and address of the server `key` (the Edit server
    /// dialog). An address of another server makes a new entry in its place,
    /// with the username only: no account, password or choice of the old
    /// server goes to a new one. Returns the key now, and the entry that
    /// left, so the caller can clear what it kept.
    ///
    /// # Errors
    ///
    /// As [`Self::add`]; [`ProfileError::Invalid`] too when `key` is not in
    /// the list.
    pub fn edit(
        &self,
        key: &str,
        name: &str,
        address: &str,
    ) -> Result<(String, Option<SavedServer>), ProfileError> {
        let (new, address) = keyed(address)?;
        let name = match name.trim() {
            "" => new.as_str(),
            n => n,
        };
        if ![name, address.as_str()].iter().all(|f| field_ok(f)) {
            return Err(ProfileError::Invalid);
        }
        let mut left = None;
        self.update(|list| {
            if new != key && list.iter().any(|e| e.key == new) {
                return Err(ProfileError::Duplicate);
            }
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            if new == key {
                name.clone_into(&mut entry.name);
                address.clone_into(&mut entry.address);
            } else {
                let mut fresh = SavedServer::new(&new, &address, name);
                fresh.username.clone_from(&entry.username);
                left = Some(std::mem::replace(entry, fresh));
            }
            Ok(())
        })?;
        Ok((new, left))
    }

    /// Records a sign-in that reached a session: updates the server's entry
    /// in place (its name and position stay) or adds one at the end, named
    /// after `key` until the user renames it. `user`, when known, joins the
    /// server's accounts (the oldest leaves past [`MAX_PROFILE_ACCOUNTS`]).
    /// Returns the accounts that left, so their keychain entries can go too.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Full`] for a new server when the list is full;
    /// [`ProfileError::Invalid`] for an empty key or an over-long field.
    pub fn remember(
        &self,
        key: &str,
        address: &str,
        username: &str,
        user: Option<UserId>,
        now: i64,
    ) -> Result<Vec<UserId>, ProfileError> {
        let mut dropped = Vec::new();
        let mut add_user = |accounts: &mut Vec<UserId>| {
            if let Some(u) = user {
                accounts.retain(|a| *a != u);
                accounts.push(u);
                if accounts.len() > MAX_PROFILE_ACCOUNTS {
                    dropped.push(accounts.remove(0));
                }
            }
        };
        if key.is_empty() || ![key, address, username].iter().all(|f| field_ok(f)) {
            return Err(ProfileError::Invalid);
        }
        self.update(|list| {
            if let Some(entry) = list.iter_mut().find(|e| e.key == key) {
                address.clone_into(&mut entry.address);
                username.clone_into(&mut entry.username);
                entry.last_connected = Some(now);
                add_user(&mut entry.accounts);
                // A new sign-in replaces what was still to be removed.
                entry.unremoved.retain(|a| Some(*a) != user);
                return Ok(());
            }
            if list.len() >= MAX_PROFILES {
                return Err(ProfileError::Full);
            }
            let mut accounts = Vec::new();
            add_user(&mut accounts);
            list.push(SavedServer {
                username: username.to_owned(),
                last_connected: Some(now),
                accounts,
                ..SavedServer::new(key, address, key)
            });
            Ok(())
        })?;
        Ok(dropped)
    }

    /// Records whether the sign-in of `user` at the server `key` is still to
    /// be removed from the keychain.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_unremoved(&self, key: &str, user: UserId, left: bool) -> Result<(), ProfileError> {
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.unremoved.retain(|a| *a != user);
            if left {
                if entry.unremoved.len() >= MAX_PROFILE_ACCOUNTS {
                    entry.unremoved.remove(0);
                }
                entry.unremoved.push(user);
            }
            Ok(())
        })
    }

    /// Sets which account's password is remembered for the server `key`
    /// and whether it signs in at launch; Auto connect needs a remembered
    /// password. Returns the account remembered before, so the caller can
    /// remove its password from the keychain when it changed.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        auto_login: bool,
    ) -> Result<Option<UserId>, ProfileError> {
        self.keep_login(key, remembered, false, auto_login)
    }

    /// Keeps only the session of `user` for the server `key`, not the
    /// password: Auto connect is on, and the session goes with it
    /// ([`Self::set_auto_login`]). Returns what [`Self::set_login`] does.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_session_login(
        &self,
        key: &str,
        user: UserId,
    ) -> Result<Option<UserId>, ProfileError> {
        self.keep_login(key, Some(user), true, true)
    }

    fn keep_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        session_only: bool,
        auto_login: bool,
    ) -> Result<Option<UserId>, ProfileError> {
        let mut before = None;
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            before = entry.remembered;
            entry.remembered = remembered;
            entry.session_only = session_only;
            entry.auto_login = auto_login && remembered.is_some();
            Ok(())
        })?;
        Ok(before)
    }

    /// The account `user` of the server `key` is called `name` now: the
    /// form offers that name from here on, unless another account signed in
    /// there since.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list or the
    /// name is too long for it.
    pub fn rename_account(&self, key: &str, user: UserId, name: &str) -> Result<(), ProfileError> {
        if !field_ok(name) {
            return Err(ProfileError::Invalid);
        }
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            if entry.accounts.last() == Some(&user) {
                name.clone_into(&mut entry.username);
            }
            Ok(())
        })
    }

    /// The account `user` of the server `key` does not exist any more: its
    /// name, password and Auto connect go; the server stays in the list.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn drop_account(&self, key: &str, user: UserId) -> Result<(), ProfileError> {
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            if entry.accounts.last() == Some(&user) {
                entry.username.clear();
            }
            entry.accounts.retain(|a| *a != user);
            if entry.remembered == Some(user) {
                entry.remembered = None;
                entry.session_only = false;
                entry.auto_login = false;
            }
            Ok(())
        })
    }

    /// Turns Auto connect on or off for the server `key`; on needs a kept
    /// sign-in. Off, a session kept without its password is not kept any
    /// more. Returns whether it is on now.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_auto_login(&self, key: &str, on: bool) -> Result<bool, ProfileError> {
        let mut now = false;
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.auto_login = on && entry.remembered.is_some();
            if entry.session_only && !on {
                entry.remembered = None;
                entry.session_only = false;
            }
            now = entry.auto_login;
            Ok(())
        })?;
        Ok(now)
    }

    /// The server `key`'s choice for content from other sites; `None` when
    /// unset or the server is not saved.
    #[must_use]
    pub fn external_content(&self, key: &str) -> Option<ExternalChoice> {
        self.read()
            .iter()
            .find(|s| s.key == key)
            .and_then(|s| s.external_content)
    }

    /// The number of the server `key`'s entry: it changes when the server is
    /// forgotten and saved again. `None` when it is not saved.
    #[must_use]
    pub fn incarnation(&self, key: &str) -> Option<u64> {
        self.incarnations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_key
            .get(key)
            .copied()
    }

    /// Sets the server `key`'s choice for content from other sites; `None`
    /// takes it back, so the next item asks again.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_external_content(
        &self,
        key: &str,
        choice: Option<ExternalChoice>,
    ) -> Result<(), ProfileError> {
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.external_content = choice;
            Ok(())
        })
    }

    /// Records what the server `key` says about itself: its name and its
    /// icon's hash. Saves nothing when both are known already, or when the
    /// server is not in the list. Returns whether something changed.
    pub fn set_face(&self, key: &str, own_name: &str, icon: Option<&str>) -> bool {
        let icon = icon.filter(|h| icon_hash_ok(h));
        let same = |e: &SavedServer| e.own_name == own_name && e.icon.as_deref() == icon;
        if !field_ok(own_name) || self.read().iter().any(|e| e.key == key && same(e)) {
            return false;
        }
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            own_name.clone_into(&mut entry.own_name);
            entry.icon = icon.map(str::to_owned);
            Ok(())
        })
        .is_ok()
    }

    /// Records that the server `key` speaks protocol `epoch`, heard at `now`
    /// (Unix seconds). Saves nothing when that is known already, or when the
    /// server is not in the list.
    pub fn set_epoch(&self, key: &str, epoch: u32, now: i64) {
        let new = |e: &SavedServer| e.key == key && e.epoch.map(|(n, _)| n) != Some(epoch);
        if !self.read().iter().any(new) {
            return;
        }
        let _ = self.update(|list| {
            let entry = list.iter_mut().find(|e| new(e));
            entry.ok_or(ProfileError::Invalid)?.epoch = Some((epoch, now));
            Ok(())
        });
    }

    /// Takes back every server's choice for content from other sites.
    ///
    /// # Errors
    ///
    /// None in practice: nothing in the list can refuse it.
    pub fn reset_external_content(&self) -> Result<(), ProfileError> {
        self.update(|list| {
            for entry in list.iter_mut() {
                entry.external_content = None;
            }
            Ok(())
        })
    }

    /// The servers to sign in to at launch, in list order.
    #[must_use]
    pub fn auto_logins(&self) -> Vec<SavedServer> {
        (self.read().iter())
            .filter(|s| s.auto_login && s.remembered.is_some())
            .cloned()
            .collect()
    }

    /// Removes the server with `key` from the list and returns it, so the
    /// caller can clear its accounts' keychain entries. Nothing on the
    /// server changes.
    pub fn forget(&self, key: &str) -> Option<SavedServer> {
        let mut removed = None;
        self.update(|list| {
            let at = list
                .iter()
                .position(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            removed = Some(list.remove(at));
            Ok(())
        })
        .ok()?;
        removed
    }

    /// Adds servers copied from the current client (section 11.4) at the
    /// end of the list, in their order. A server already in the list keeps
    /// its entry; entries past [`MAX_PROFILES`], whose key is not their
    /// address's, or with an over-long field are skipped. Nothing is
    /// remembered or set to sign in at launch: passwords are never copied.
    /// One change for the sink, if anything was added.
    pub fn import(&self, found: &[SavedServer]) -> ProfileImport {
        let mut out = ProfileImport::default();
        let _ = self.update(|list| {
            for s in found {
                let key_matches = ServerAddr::parse(&s.address, AddrPolicy::default())
                    .is_ok_and(|a| a.key().as_str() == s.key);
                let fields_ok = key_matches
                    && [&s.key, &s.address, &s.name, &s.username]
                        .iter()
                        .all(|f| field_ok(f));
                if !fields_ok {
                    out.skipped += 1;
                } else if list.iter().any(|e| e.key == s.key) {
                    out.kept += 1;
                } else if list.len() >= MAX_PROFILES {
                    out.skipped += 1;
                } else {
                    list.push(SavedServer {
                        key: s.key.clone(),
                        address: s.address.clone(),
                        name: if s.name.is_empty() {
                            s.key.clone()
                        } else {
                            s.name.clone()
                        },
                        username: s.username.clone(),
                        last_connected: s.last_connected,
                        accounts: Vec::new(),
                        unremoved: Vec::new(),
                        remembered: None,
                        session_only: false,
                        auto_login: false,
                        external_content: None,
                        own_name: String::new(),
                        icon: None,
                        epoch: None,
                    });
                    out.added += 1;
                    out.added_keys.push(s.key.clone());
                }
            }
            if out.added == 0 {
                return Err(ProfileError::Duplicate);
            }
            Ok(())
        });
        out
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<SavedServer>> {
        self.servers.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(
        &self,
        change: impl FnOnce(&mut Vec<SavedServer>) -> Result<(), ProfileError>,
    ) -> Result<(), ProfileError> {
        let mut list = self.servers.write().unwrap_or_else(PoisonError::into_inner);
        change(&mut list)?;
        self.incarnations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .follow(&list);
        if let Some(sink) = &self.sink {
            sink.profiles_changed(&list);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<Vec<String>>>);

    impl ProfileSink for Recorder {
        fn profiles_changed(&self, servers: &[SavedServer]) {
            self.0
                .lock()
                .unwrap()
                .push(servers.iter().map(|s| s.key.clone()).collect());
        }
    }

    fn found(key: &str, name: &str) -> SavedServer {
        SavedServer {
            key: key.into(),
            address: key.into(),
            name: name.into(),
            username: "alice".into(),
            last_connected: Some(5),
            accounts: vec![UserId::new(9).unwrap()],
            unremoved: Vec::new(),
            remembered: UserId::new(9),
            session_only: false,
            auto_login: true,
            external_content: Some(ExternalChoice::Auto),
            own_name: String::new(),
            icon: None,
            epoch: None,
        }
    }

    /// The epoch is written when it is new, with the day it was heard, and
    /// comes back from the file.
    #[test]
    fn a_servers_epoch_is_kept_from_when_it_changed() {
        let sink = Arc::new(Recorder::default());
        let store = ProfileStore::new(Some(sink.clone()));
        let key = store.add("", "a.example.org").unwrap();
        for (epoch, now) in [(2, 10), (2, 20), (3, 30), (3, 40)] {
            store.set_epoch(&key, epoch, now);
        }
        store.set_epoch("gone.example:443", 3, 50);
        assert_eq!(sink.0.lock().unwrap().len(), 3, "added, 2 and 3");
        let list = store.list();
        assert_eq!(list[0].epoch, Some((3, 30)));
        let back = ProfileStore::from_file(ProfileStore::to_file(&list), None);
        assert_eq!(back.list(), list);
    }

    /// The user's own name for a server wins over the server's; what the
    /// server says is written once, and a hash of another shape is dropped.
    #[test]
    fn a_server_shows_its_own_name_until_the_user_names_it() {
        let sink = Arc::new(Recorder::default());
        let store = ProfileStore::new(Some(sink.clone()));
        let plain = store.add("", "a.example.org").unwrap();
        let named = store.add("Mine", "b.example.org").unwrap();
        let shown = || -> Vec<String> {
            let list = store.list();
            list.iter().map(|s| s.shown_name().to_owned()).collect()
        };
        assert_eq!(shown(), [plain.as_str(), "Mine"]);
        assert!(store.set_face(&plain, "Friends", Some("0123456789abcdef")));
        assert!(store.set_face(&named, "Club", Some("../../etc/passwd")));
        assert_eq!(shown(), ["Friends", "Mine"]);
        assert_eq!(store.list()[1].icon, None);
        let writes = sink.0.lock().unwrap().len();
        assert!(!store.set_face(&plain, "Friends", Some("0123456789abcdef")));
        assert!(!store.set_face("gone.example:443", "Friends", None));
        assert_eq!(sink.0.lock().unwrap().len(), writes);
    }

    /// Another way to write the same server's address changes only that; a
    /// new server takes the place in the list and the username, no more.
    #[test]
    fn an_edited_server_keeps_its_sign_in_only_at_its_own_address() {
        let store = ProfileStore::new(None);
        let first = store.add("First", "a.example.org").unwrap();
        store.add("", "b.example.org").unwrap();
        let user = UserId::new(9);
        store
            .remember(&first, "a.example.org", "alice", user, 5)
            .unwrap();
        store.set_login(&first, user, true).unwrap();

        let (key, left) = store.edit(&first, " ", "A.Example.org").unwrap();
        assert_eq!((key.as_str(), left), (first.as_str(), None));
        let now = store.list().remove(0);
        assert_eq!((now.given_name(), now.remembered), (None, user));

        let before = store.list();
        let refused = [
            (first.as_str(), "b.example.org", ProfileError::Duplicate),
            (first.as_str(), "not an address", ProfileError::Address),
            ("gone.example.org", "c.example.org", ProfileError::Invalid),
        ];
        for (key, address, why) in refused {
            assert_eq!(store.edit(key, "", address), Err(why), "{address}");
        }
        assert_eq!(store.list(), before);

        let (key, left) = store.edit(&first, "New", "c.example.org").unwrap();
        assert_eq!(left.as_ref(), Some(&before[0]));
        let mut expected = SavedServer::new(&key, "c.example.org", "New");
        expected.username = "alice".into();
        assert_eq!(store.list(), [expected, before[1].clone()]);
    }

    #[test]
    fn a_renamed_or_deleted_account_updates_its_own_server_entry() {
        let store = ProfileStore::new(None);
        let (old, now) = (UserId::new(4).unwrap(), UserId::new(9).unwrap());
        let key = "a.example.org";
        for (name, user) in [("bob", old), ("alice", now)] {
            store.remember(key, key, name, Some(user), 5).unwrap();
        }
        store.set_login(key, Some(now), true).unwrap();
        let entry = || store.list().remove(0);

        store.rename_account(key, old, "robert").unwrap();
        assert_eq!(entry().username, "alice", "the last one signed in");
        store.rename_account(key, now, "alicia").unwrap();
        assert_eq!(entry().username, "alicia");

        store.drop_account(key, old).unwrap();
        let e = entry();
        assert_eq!((e.accounts, e.remembered), (vec![now], Some(now)));
        assert_eq!((e.username.as_str(), e.auto_login), ("alicia", true));
        store.drop_account(key, now).unwrap();
        let e = entry();
        assert_eq!((e.accounts, e.remembered), (Vec::new(), None));
        assert_eq!((e.username.as_str(), e.auto_login), ("", false));
        assert_eq!(
            store.drop_account("b.example.org", now),
            Err(ProfileError::Invalid)
        );
    }

    #[test]
    fn import_appends_new_servers_keeps_existing_ones_and_remembers_nothing() {
        let sink = Arc::new(Recorder::default());
        let store = ProfileStore::new(Some(sink.clone()));
        store.add("Mine", "a.example.org").unwrap();
        let writes_before = sink.0.lock().unwrap().len();
        let long = "n".repeat(MAX_PROFILE_FIELD_BYTES + 1);
        let done = store.import(&[
            found("a.example.org", "Theirs"),
            found("b.example.org", ""),
            found("c.example.org", &long),
        ]);
        assert_eq!(
            done,
            ProfileImport {
                added: 1,
                added_keys: vec!["b.example.org".into()],
                kept: 1,
                skipped: 1
            }
        );
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Mine");
        let b = &list[1];
        assert_eq!(b.name, "b.example.org");
        assert_eq!(b.username, "alice");
        assert_eq!(b.last_connected, Some(5));
        assert!(b.accounts.is_empty() && b.remembered.is_none() && !b.auto_login);
        assert_eq!(sink.0.lock().unwrap().len(), writes_before + 1);
        assert_eq!(store.import(&[found("b.example.org", "x")]).added, 0);
        assert_eq!(sink.0.lock().unwrap().len(), writes_before + 1);
    }

    #[test]
    fn import_stops_at_the_list_cap() {
        let store = ProfileStore::new(None);
        let many: Vec<_> = (0..MAX_PROFILES + 2)
            .map(|i| found(&format!("s{i}.example.org"), "S"))
            .collect();
        let done = store.import(&many);
        assert_eq!(done.added, MAX_PROFILES);
        assert_eq!(done.skipped, 2);
    }

    #[test]
    fn a_sign_in_updates_its_entry_in_place_and_new_servers_go_last() {
        let sink = Arc::new(Recorder::default());
        let store = ProfileStore::new(Some(sink.clone()));
        store.remember("a", "a:8443", "alice", None, 1).unwrap();
        store.remember("b", "b", "bob", None, 2).unwrap();
        store.remember("a", "A:8443", "alice2", None, 3).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].key, "a");
        assert_eq!(list[0].address, "A:8443");
        assert_eq!(list[0].username, "alice2");
        assert_eq!(list[0].last_connected, Some(3));
        assert_eq!(sink.0.lock().unwrap().len(), 3);
        assert_eq!(store.forget("a").map(|s| s.key), Some("a".to_owned()));
        assert!(
            store.forget("a").is_none(),
            "a second forget changes nothing"
        );
        assert_eq!(
            sink.0.lock().unwrap().last().unwrap(),
            &vec!["b".to_owned()]
        );
        assert_eq!(sink.0.lock().unwrap().len(), 4, "a no-op writes nothing");
    }

    #[test]
    fn a_server_added_by_hand_is_keyed_like_a_sign_in() {
        let store = ProfileStore::new(None);
        let key = store.add(" Home ", " Chat.Example.org:8443 ").unwrap();
        assert_eq!(
            store.add("", "chat.example.org:8443"),
            Err(ProfileError::Duplicate)
        );
        assert_eq!(store.add("x", "not a host!"), Err(ProfileError::Address));
        store
            .remember(&key, "chat.example.org:8443", "alice", None, 5)
            .unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Home", "a sign-in keeps the chosen name");
        assert_eq!(list[0].username, "alice");
    }

    #[test]
    fn a_full_list_refuses_a_new_server_but_updates_a_known_one() {
        let store = ProfileStore::new(None);
        for i in 0..MAX_PROFILES {
            store.remember(&format!("s{i}"), "x", "u", None, 0).unwrap();
        }
        assert_eq!(
            store.remember("new", "x", "u", None, 0),
            Err(ProfileError::Full)
        );
        assert_eq!(store.remember("s0", "x", "u", None, 9), Ok(Vec::new()));
        assert_eq!(
            store.remember("", "x", "u", None, 0),
            Err(ProfileError::Invalid)
        );
        for id in 1..=20 {
            store.remember("s1", "x", "u", UserId::new(id), 0).unwrap();
        }
        store.remember("s1", "x", "u", UserId::new(10), 0).unwrap();
        let accounts: Vec<i64> = store.list()[1].accounts.iter().map(|u| u.get()).collect();
        assert_eq!(accounts.len(), MAX_PROFILE_ACCOUNTS);
        assert_eq!(
            accounts.first(),
            Some(&5),
            "the oldest accounts leave first"
        );
        assert_eq!(
            accounts.last(),
            Some(&10),
            "a returning account moves to the end"
        );
    }

    #[test]
    fn auto_login_needs_a_remembered_password() {
        let store = ProfileStore::new(None);
        let (a, b) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        store.remember("s", "s", "alice", Some(a), 0).unwrap();
        assert_eq!(store.set_login("s", None, true), Ok(None));
        assert!(!store.list()[0].auto_login, "no password, no auto login");
        assert!(store.auto_logins().is_empty());
        assert_eq!(store.set_login("s", Some(a), true), Ok(None));
        assert_eq!(store.auto_logins()[0].remembered, Some(a));
        assert_eq!(
            store.set_login("s", Some(b), false),
            Ok(Some(a)),
            "the caller learns whose password to drop"
        );
        assert!(store.auto_logins().is_empty());
        assert_eq!(store.set_auto_login("s", true), Ok(true));
        assert_eq!(store.set_auto_login("s", false), Ok(false));
        store.remember("t", "t", "tom", Some(a), 0).unwrap();
        store.set_login("t", Some(a), true).unwrap();
        store.set_auto_login("s", true).unwrap();
        let on: Vec<bool> = store.list().iter().map(|s| s.auto_login).collect();
        assert_eq!(on, [true, true], "every ticked server signs in at launch");
        store.set_login("t", Some(a), false).unwrap();
        assert_eq!(
            store.set_login("gone", None, false),
            Err(ProfileError::Invalid)
        );
        let file = ProfileStore::to_file(&store.list());
        assert_eq!(file.servers[0].remembered, Some(2));
        let back = ProfileStore::from_file(file, None).list();
        assert_eq!(back[0].remembered, Some(b));
        assert_eq!(back[0].password_of(), Some(b));
    }

    /// Auto connect without Remember password keeps the session alone, and
    /// only as long as it is on.
    #[test]
    fn auto_login_keeps_a_session_without_its_password() {
        let store = ProfileStore::new(None);
        let a = UserId::new(1).unwrap();
        store.remember("s", "s", "alice", Some(a), 0).unwrap();
        assert_eq!(store.set_session_login("s", a), Ok(None));
        let file = ProfileStore::to_file(&store.list());
        let back = ProfileStore::from_file(file, None);
        assert_eq!(back.auto_logins()[0].remembered, Some(a));
        assert_eq!(back.auto_logins()[0].password_of(), None);

        assert_eq!(back.set_auto_login("s", false), Ok(false));
        assert_eq!(back.list()[0].remembered, None);
        store.set_login("s", Some(a), true).unwrap();
        assert_eq!(store.list()[0].password_of(), Some(a));
        store.set_auto_login("s", false).unwrap();
        assert_eq!(store.list()[0].password_of(), Some(a), "its own box");
    }

    #[test]
    fn a_server_saved_again_gets_a_new_incarnation() {
        let store = ProfileStore::new(None);
        assert_eq!(store.incarnation("s"), None);
        store.remember("s", "s", "alice", None, 0).unwrap();
        let first = store.incarnation("s").unwrap();
        store.remember("s", "s", "alice", None, 1).unwrap();
        store
            .set_external_content("s", Some(ExternalChoice::Auto))
            .unwrap();
        assert_eq!(store.incarnation("s"), Some(first), "same entry");
        store.forget("s");
        assert_eq!(store.incarnation("s"), None);
        store.remember("s", "s", "alice", None, 2).unwrap();
        assert_ne!(store.incarnation("s"), Some(first));
        assert_eq!(store.external_content("s"), None, "forgotten with it");
        let file = ProfileStore::to_file(&store.list());
        assert!(
            ProfileStore::from_file(file, None)
                .incarnation("s")
                .is_some()
        );
    }

    #[test]
    fn the_external_content_choice_round_trips_and_old_entries_are_unset() {
        let sink = Arc::new(Recorder::default());
        let store = ProfileStore::new(Some(sink.clone()));
        store.remember("s", "s", "alice", None, 0).unwrap();
        store.remember("t", "t", "tom", None, 0).unwrap();
        assert_eq!(store.external_content("s"), None);
        let writes = sink.0.lock().unwrap().len();
        store
            .set_external_content("s", Some(ExternalChoice::Auto))
            .unwrap();
        store
            .set_external_content("t", Some(ExternalChoice::Ask))
            .unwrap();
        assert_eq!(sink.0.lock().unwrap().len(), writes + 2, "each is written");
        assert_eq!(
            store.set_external_content("gone", None),
            Err(ProfileError::Invalid)
        );
        store.set_external_content("t", None).unwrap();
        assert_eq!(store.external_content("t"), None, "a choice taken back");
        store
            .set_external_content("t", Some(ExternalChoice::Ask))
            .unwrap();
        let file = ProfileStore::to_file(&store.list());
        assert_eq!(file.servers[0].external_content.as_deref(), Some("auto"));
        let back = ProfileStore::from_file(file, None);
        assert_eq!(back.external_content("s"), Some(ExternalChoice::Auto));
        assert_eq!(back.external_content("t"), Some(ExternalChoice::Ask));

        let old: ProfileFile = serde_json::from_str(
            r#"{"servers":[{"key":"o","address":"o"},{"key":"x","address":"x","external_content":"later"}]}"#,
        )
        .unwrap();
        let old = ProfileStore::from_file(old, None);
        assert_eq!(old.external_content("o"), None, "a file from before");
        assert_eq!(old.external_content("x"), None, "an unknown value");
    }

    /// The account pushed off a full list is handed back, and a left-over
    /// mark goes with the account's next sign-in.
    #[test]
    fn dropped_accounts_are_returned_and_a_sign_in_clears_the_mark() {
        let store = ProfileStore::new(None);
        let id = |n| UserId::new(n).unwrap();
        for n in 1..=16 {
            let dropped = store.remember("s", "x", "u", Some(id(n)), 0).unwrap();
            assert!(dropped.is_empty());
        }
        assert_eq!(
            store.remember("s", "x", "u", Some(id(17)), 0),
            Ok(vec![id(1)])
        );
        store.set_unremoved("s", id(17), true).unwrap();
        assert_eq!(store.list()[0].unremoved, [id(17)]);
        store.remember("s", "x", "u", Some(id(17)), 1).unwrap();
        assert!(store.list()[0].unremoved.is_empty());
    }
}
