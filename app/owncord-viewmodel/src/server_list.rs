//! `ServerList`: the servers in the top bar (section 4.7), with a
//! connection badge for the live one.

use std::sync::Arc;
use std::time::Instant;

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
            | ConnectionState::Unreadable { .. } => Self::Reconnecting,
            ConnectionState::Paused(_) => Self::NeedsCertificate,
            ConnectionState::Terminal(_) => Self::Ended,
            ConnectionState::Closed => Self::Offline,
            // A state added later reads as connecting until it is mapped.
            _ => Self::Connecting,
        }
    }
}

/// Why a session that was connected is not now, or soon will not be (the
/// offline banner, UI-07). `None` on [`ServerEntry::lost`] while connected
/// with no restart announced, before the first connection, and once the
/// session needs the user (certificate) or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// Dialling again.
    Dialling,
    /// Waiting until `at`; `can_retry_now` when Retry now may cut it short
    /// (not while waiting out an announced restart).
    Waiting {
        /// When the next dial starts.
        at: Instant,
        /// Retry now may cut the wait short.
        can_retry_now: bool,
    },
    /// Still connected: the server restarts at `at`.
    Restarting {
        /// When the connection drops.
        at: Instant,
    },
    /// The server said it is busy; it says when to come back.
    Busy,
    /// The server answered, but this build cannot read its state. Trying
    /// again at `at`. Shown on a first connection too: there is no other
    /// sign of it.
    Unreadable {
        /// When the next dial starts.
        at: Instant,
    },
}

impl Lost {
    /// Whether nothing reaches the server: not while a restart is only
    /// announced.
    pub fn is_offline(self) -> bool {
        !matches!(self, Self::Restarting { .. })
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
    /// What its open DMs add to the app's badge.
    pub direct: u32,
    /// The signed-in user's id (mentions of the reader), when known.
    pub user: Option<UserId>,
    /// The connection was lost and is being won back.
    pub lost: Option<Lost>,
    connected_once: bool,
}

impl ServerEntry {
    fn new(key: &str, name: &str) -> Self {
        Self {
            key: Arc::from(key),
            name: Arc::from(name),
            session: None,
            badge: ConnectionBadge::Offline,
            user_name: None,
            unread: false,
            mentions: 0,
            direct: 0,
            user: None,
            lost: None,
            connected_once: false,
        }
    }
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
                self.entries.push(ServerEntry::new(key, name));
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
            e.lost = None;
            e.connected_once = false;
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

    /// Records what the open DMs of `session` add to the app's badge.
    /// Returns whether it changed.
    pub fn set_direct(&mut self, session: SessionId, direct: u32) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if e.direct != direct => {
                e.direct = direct;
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

    /// Records the connection state of `session`. Returns whether the badge
    /// or the lost state changed.
    pub fn set_state(&mut self, session: SessionId, state: &ConnectionState) -> bool {
        let badge = ConnectionBadge::from(state);
        let Some(e) = self.entries.iter_mut().find(|e| e.session == Some(session)) else {
            return false;
        };
        e.connected_once |= badge == ConnectionBadge::Connected
            || matches!(state, ConnectionState::Unreadable { .. });
        let lost = if e.connected_once {
            lost_of(state)
        } else {
            None
        };
        let changed = (e.badge, e.lost) != (badge, lost);
        e.badge = badge;
        e.lost = lost;
        changed
    }

    /// The session ended: its entry stays, signed out.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) => {
                e.session = None;
                e.badge = ConnectionBadge::Offline;
                e.lost = None;
                e.unread = false;
                e.mentions = 0;
                e.direct = 0;
                true
            }
            None => false,
        }
    }
}

fn lost_of(state: &ConnectionState) -> Option<Lost> {
    match state {
        ConnectionState::Connecting { .. } => Some(Lost::Dialling),
        ConnectionState::Reconnecting {
            retry_at,
            can_retry_now,
            ..
        } => Some(Lost::Waiting {
            at: *retry_at,
            can_retry_now: *can_retry_now,
        }),
        ConnectionState::Connected {
            restart_at: Some(at),
            ..
        } => Some(Lost::Restarting { at: *at }),
        ConnectionState::ServerBusy => Some(Lost::Busy),
        ConnectionState::Unreadable { retry_at } => Some(Lost::Unreadable { at: *retry_at }),
        _ => None,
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

    #[test]
    fn only_a_connection_that_was_up_counts_as_lost() {
        use owncord_client::types::AttemptId;
        let s = SessionId::new(3).unwrap();
        let mut l = ServerList::new();
        l.signed_in("chat.example", "chat.example", s);
        let at = Instant::now();
        let waiting = ConnectionState::Reconnecting {
            failures: 1,
            retry_at: at,
            can_retry_now: true,
        };
        assert!(l.set_state(s, &waiting));
        assert_eq!(l.active().unwrap().lost, None, "never connected yet");
        let mut first = l.clone();
        assert!(first.set_state(s, &ConnectionState::Unreadable { retry_at: at }));
        let e = first.active().unwrap();
        assert_eq!(e.badge, ConnectionBadge::Reconnecting);
        assert_eq!(e.lost, Some(Lost::Unreadable { at }), "said the first time");
        l.set_state(
            s,
            &ConnectionState::Connected {
                attempt: AttemptId(1),
                restart_at: None,
            },
        );
        assert_eq!(l.active().unwrap().lost, None);
        assert!(l.set_state(s, &waiting));
        assert_eq!(
            l.active().unwrap().lost,
            Some(Lost::Waiting {
                at,
                can_retry_now: true
            })
        );
        assert!(l.set_state(
            s,
            &ConnectionState::Connecting {
                attempt: AttemptId(2)
            }
        ));
        assert_eq!(l.active().unwrap().lost, Some(Lost::Dialling));
        assert!(l.set_state(
            s,
            &ConnectionState::Connected {
                attempt: AttemptId(2),
                restart_at: None,
            }
        ));
        assert_eq!(l.active().unwrap().lost, None);
        // An announced restart is said while everything still works.
        assert!(l.set_state(
            s,
            &ConnectionState::Connected {
                attempt: AttemptId(2),
                restart_at: Some(at),
            }
        ));
        let e = l.active().unwrap();
        assert_eq!(e.badge, ConnectionBadge::Connected);
        assert_eq!(e.lost, Some(Lost::Restarting { at }));
        assert!(!e.lost.unwrap().is_offline(), "everything still works");
        l.set_state(s, &waiting);
        // A new session on the server starts over.
        l.signed_in("chat.example", "chat.example", SessionId::new(4).unwrap());
        assert_eq!(l.active().unwrap().lost, None);
    }
}
