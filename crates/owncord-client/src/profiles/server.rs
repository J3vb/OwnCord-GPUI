//! One saved server, and how the profile file holds it.

use owncord_persist::ProfileEntry;
use owncord_proto::UserId;
use owncord_transport::ServerKey;

use crate::platform::server_key_of;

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
    pub(super) fn new(key: &str, address: &str, name: &str) -> Self {
        Self {
            key: key.to_owned(),
            address: address.to_owned(),
            name: name.to_owned(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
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

/// Whether `name`, the [`SavedServer::shown_name`] of the server `key`, gives
/// its address away: it is the address in any form, or holds its host.
#[must_use]
pub fn name_is_address(key: &str, name: &str) -> bool {
    let host = host_of(key);
    let is_host = |k: ServerKey| host_of(k.as_str()) == host;
    let whole = host.contains(['.', ':']);
    name == key
        || server_key_of(name).is_some_and(is_host)
        || (whole && name.to_lowercase().contains(host))
}

/// The host of the server key `key`.
fn host_of(key: &str) -> &str {
    match key.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => key,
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
            unremoved: Vec::new(),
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
pub(super) fn icon_hash_ok(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
