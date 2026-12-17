//! `ServerList`: the servers in the top bar (section 4.7), with a
//! connection badge for the live one.

use std::sync::Arc;

use owncord_client::types::{ConnectionState, SessionId, UserId};

/// The connection state as the top bar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionBadge {
    /// Not signed in.
    #[default]
    Offline,
    /// Dialling or authenticating.
    Connecting,
    /// Connected.
    Connected,
    /// Waiting to reconnect (also `SERVER_BUSY` and a restart countdown).
    Reconnecting,
    /// Waiting for the user to confirm the certificate.
    NeedsCertificate,
    /// Ended for good (auth failure, replaced, epoch, banned).
    Ended,
}

impl From<&ConnectionState> for ConnectionBadge {
    fn from(s: &ConnectionState) -> Self {
        match s {
            ConnectionState::Connecting { .. } => Self::Connecting,
            ConnectionState::Connected { .. } => Self::Connected,
            ConnectionState::Reconnecting { .. }
            | ConnectionState::ServerBusy
            | ConnectionState::RestartCountdown { .. } => Self::Reconnecting,
            ConnectionState::Paused(_) => Self::NeedsCertificate,
            ConnectionState::Terminal(_) => Self::Ended,
            ConnectionState::Closed => Self::Offline,
            // A state added later reads as connecting until it is mapped.
            _ => Self::Connecting,
        }
    }
}

/// One server in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEntry {
    /// The server key (TLS-3), unique in the list.
    pub key: Arc<str>,
    /// The name shown.
    pub name: Arc<str>,
    /// The live session, if signed in.
    pub session: Option<SessionId>,
    /// Connection state of that session.
    pub badge: ConnectionBadge,
    /// The signed-in user's name (the user bar), when known.
    pub user_name: Option<Arc<str>>,
    /// Some channel has unread messages (the tab's dot, UI-08).
    pub unread: bool,
    /// Unread mentions across the server (the tab's red count).
    pub mentions: u32,
    /// The signed-in user's id (mentions of the reader), when known.
    pub user: Option<UserId>,
}

/// The servers in top-bar order and the active one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ServerList {
    entries: Vec<ServerEntry>,
    active: Option<usize>,
}

impl ServerList {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The entries, in order.
    pub fn entries(&self) -> &[ServerEntry] {
        &self.entries
    }

    /// The active entry.
    pub fn active(&self) -> Option<&ServerEntry> {
        self.active.and_then(|i| self.entries.get(i))
    }

    /// Adds or updates the server `key` with its live session and makes it
    /// active. Returns whether anything changed.
    pub fn signed_in(&mut self, key: &str, name: &str, session: SessionId) -> bool {
        let at = match self.entries.iter().position(|e| &*e.key == key) {
            Some(i) => i,
            None => {
                self.entries.push(ServerEntry {
                    key: Arc::from(key),
                    name: Arc::from(name),
                    session: None,
                    badge: ConnectionBadge::Offline,
                    user_name: None,
                    unread: false,
                    mentions: 0,
                    user: None,
                });
                self.entries.len() - 1
            }
        };
        let mut changed = self.active != Some(at);
        self.active = Some(at);
        if let Some(e) = self.entries.get_mut(at)
            && e.session != Some(session)
        {
            e.session = Some(session);
            e.badge = ConnectionBadge::Connecting;
            changed = true;
        }
        changed
    }

    /// Records the unread state of `session`'s server. Returns whether it
    /// changed.
    pub fn set_unread(&mut self, session: SessionId, unread: bool, mentions: u32) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if (e.unread, e.mentions) != (unread, mentions) => {
                e.unread = unread;
                e.mentions = mentions;
                true
            }
            _ => false,
        }
    }

    /// Makes `session`'s server the active one. Returns whether it changed.
    pub fn activate(&mut self, session: SessionId) -> bool {
        let at = self.entries.iter().position(|e| e.session == Some(session));
        if at.is_some() && at != self.active {
            self.active = at;
            true
        } else {
            false
        }
    }

    /// Names the user signed in on `session`. Returns whether it changed.
    pub fn set_user_name(&mut self, session: SessionId, name: &str) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if e.user_name.as_deref() != Some(name) => {
                e.user_name = Some(Arc::from(name));
                true
            }
            _ => false,
        }
    }

    /// Records the id of the user signed in on `session`. Returns whether
    /// it changed.
    pub fn set_user(&mut self, session: SessionId, user: UserId) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if e.user != Some(user) => {
                e.user = Some(user);
                true
            }
            _ => false,
        }
    }

    /// The entry signed in as `session`.
    pub fn entry(&self, session: SessionId) -> Option<&ServerEntry> {
        self.entries.iter().find(|e| e.session == Some(session))
    }

    /// The user signed in on `session`.
    pub fn user(&self, session: SessionId) -> Option<UserId> {
        self.entries
            .iter()
            .find(|e| e.session == Some(session))
            .and_then(|e| e.user)
    }

    /// Records the connection state of `session`. Returns whether a badge
    /// changed.
    pub fn set_state(&mut self, session: SessionId, state: &ConnectionState) -> bool {
        let badge = ConnectionBadge::from(state);
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if e.badge != badge => {
                e.badge = badge;
                true
            }
            _ => false,
        }
    }

    /// The session ended: its entry stays, signed out.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) => {
                e.session = None;
                e.badge = ConnectionBadge::Offline;
                e.unread = false;
                e.mentions = 0;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_state_and_end() {
        let s = SessionId::new(3).unwrap();
        let mut l = ServerList::new();
        assert!(l.signed_in("chat.example", "chat.example", s));
        assert!(!l.signed_in("chat.example", "chat.example", s));
        assert_eq!(l.active().unwrap().badge, ConnectionBadge::Connecting);
        assert!(l.set_user_name(s, "alice"));
        assert!(!l.set_user_name(s, "alice"));
        assert_eq!(l.active().unwrap().user_name.as_deref(), Some("alice"));
        assert!(l.set_state(s, &ConnectionState::Closed));
        assert!(!l.set_state(SessionId::new(4).unwrap(), &ConnectionState::Closed));
        assert_eq!(l.entry(s).unwrap().name.as_ref(), "chat.example");
        assert!(l.entry(SessionId::new(4).unwrap()).is_none());
        assert!(l.session_ended(s));
        assert!(l.entry(s).is_none(), "an ended session has no entry");
        assert_eq!(l.entries().len(), 1);
        assert_eq!(l.active().unwrap().session, None);
    }
}
