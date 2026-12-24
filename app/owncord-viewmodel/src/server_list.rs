//! `ServerList`: the servers in the top bar (section 4.7), with a
//! connection badge for the live one.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Instant;

use owncord_client::types::{
    ConnectionState, PendingCert, SessionId, TerminalReason, Unreached, UserId,
};

use crate::revision::Revision;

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

/// Why a session ended for good (the page in its server's tab, UI-46).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionEnd {
    /// The server no longer accepts the sign-in.
    SignedOut,
    /// The same sign-in is in use somewhere else.
    Elsewhere,
    /// The account is banned.
    Banned,
    /// The server needs a newer app.
    AppTooOld,
    /// The app needs a newer server.
    ServerTooOld,
    /// The two cannot talk and the server did not say which one is older.
    Incompatible,
    /// The server did not finish the first sign-in in time.
    NoAnswer,
}

impl From<TerminalReason> for SessionEnd {
    fn from(r: TerminalReason) -> Self {
        match r {
            TerminalReason::SessionReplaced => Self::Elsewhere,
            TerminalReason::Banned => Self::Banned,
            TerminalReason::SignInTimedOut => Self::NoAnswer,
            TerminalReason::EpochUnsupported { client, server, .. } => {
                if server == 0 {
                    Self::Incompatible
                } else {
                    match client.cmp(&server) {
                        Ordering::Less => Self::AppTooOld,
                        Ordering::Greater => Self::ServerTooOld,
                        Ordering::Equal => Self::Incompatible,
                    }
                }
            }
            // A refused token; a reason added later also ends the sign-in.
            _ => Self::SignedOut,
        }
    }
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
    /// The connection was lost and is being won back, or the server gave no
    /// answer yet since the app started.
    pub lost: Option<Lost>,
    /// Why the last try to win the connection back failed; `None` while
    /// none did.
    pub missed: Option<Unreached>,
    /// Something in front of the server answers instead of it, so pictures,
    /// uploads and older messages fail while the connection is up.
    pub filtered: bool,
    /// The session was connected at some time.
    pub reached: bool,
    /// The session ended for good; it is closed once the user leaves its
    /// page.
    pub ended: Option<SessionEnd>,
    /// The server shows another certificate than the pinned one: the
    /// session waits for the user's decision.
    pub certificate: Option<PendingCert>,
    /// How many days it keeps messages (`0`: until they are deleted), once
    /// it said so.
    pub retention_days: Option<u32>,
    /// Losing the connection is news: it was up, or is waited for.
    counts: bool,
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
            missed: None,
            filtered: false,
            ended: None,
            certificate: None,
            retention_days: None,
            reached: false,
            counts: false,
        }
    }
}

/// The servers in top-bar order and the active one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ServerList {
    entries: Vec<ServerEntry>,
    active: Option<usize>,
    /// The servers a launch still signs in to, by key.
    launching: Vec<Arc<str>>,
    /// Moves with what a server lets its users do, which is not kept here.
    touched: Revision,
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

    /// Whether the launch still signs in to the server `key`.
    pub fn is_launching(&self, key: &str) -> bool {
        self.launching.iter().any(|k| &**k == key)
    }

    /// The launch signs in to the server `key`, or is done with it.
    pub fn set_launching(&mut self, key: &Arc<str>, on: bool) {
        self.launching.retain(|k| k != key);
        if on {
            self.launching.push(Arc::clone(key));
        }
    }

    /// What a server lets its users do changed: whoever follows the list
    /// looks at that again.
    pub(crate) fn touch(&mut self) {
        self.touched.bump();
    }

    /// The list with nothing unread: what shows apart from the server tabs.
    pub(crate) fn without_counts(&self) -> Self {
        let mut list = self.clone();
        for e in &mut list.entries {
            (e.unread, e.mentions, e.direct) = (false, 0, 0);
        }
        list
    }

    /// The active entry.
    pub fn active(&self) -> Option<&ServerEntry> {
        self.active.and_then(|i| self.entries.get(i))
    }

    /// Adds or updates the server `key` with its live session and makes it
    /// active. Returns whether anything changed.
    pub fn signed_in(&mut self, key: &str, name: &str, session: SessionId) -> bool {
        let (at, changed) = self.enter(key, name, session);
        let switched = self.active != Some(at);
        self.active = Some(at);
        changed || switched
    }

    /// Adds or updates the server `key` with its live session behind the
    /// active one. New servers of a launch stand in the order of `launched`.
    pub fn signed_in_behind(
        &mut self,
        key: &str,
        name: &str,
        session: SessionId,
        launched: &[Arc<str>],
    ) {
        let (at, _) = self.enter(key, name, session);
        let rank = |k: &str| launched.iter().position(|l| &**l == k);
        let mine = rank(key);
        let to = (self.entries.iter())
            .position(|e| mine.is_some() && rank(&e.key) > mine)
            .filter(|to| *to < at);
        if let Some(to) = to {
            let entry = self.entries.remove(at);
            self.entries.insert(to, entry);
            self.active = self.active.map(|a| match a {
                a if a == at => to,
                a if (to..at).contains(&a) => a + 1,
                a => a,
            });
        }
        self.active.get_or_insert(to.unwrap_or(at));
    }

    /// `session` started without an answer of its server: it is waited for.
    pub fn wait_for(&mut self, session: SessionId) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.session == Some(session))
            && !e.reached
        {
            e.counts = true;
            if e.badge == ConnectionBadge::Connecting {
                e.lost = Some(Lost::Dialling);
            }
        }
    }

    fn enter(&mut self, key: &str, name: &str, session: SessionId) -> (usize, bool) {
        let at = match self.entries.iter().position(|e| &*e.key == key) {
            Some(i) => i,
            None => {
                self.entries.push(ServerEntry::new(key, name));
                self.entries.len() - 1
            }
        };
        let mut changed = false;
        if let Some(e) = self.entries.get_mut(at)
            && e.session != Some(session)
        {
            e.session = Some(session);
            e.badge = ConnectionBadge::Connecting;
            e.lost = None;
            e.missed = None;
            e.filtered = false;
            e.ended = None;
            e.certificate = None;
            e.reached = false;
            e.counts = false;
            changed = true;
        }
        (at, changed)
    }

    /// Shows the server `key` as `name`. Returns whether it changed.
    pub fn rename(&mut self, key: &str, name: &str) -> bool {
        match self.entries.iter_mut().find(|e| &*e.key == key) {
            Some(e) if &*e.name != name => {
                e.name = Arc::from(name);
                true
            }
            _ => false,
        }
    }

    /// Records how many days the server `key` keeps messages. Returns
    /// whether it changed.
    pub fn set_retention(&mut self, key: &str, days: Option<u32>) -> bool {
        match self.entries.iter_mut().find(|e| &*e.key == key) {
            Some(e) if e.retention_days != days => {
                e.retention_days = days;
                true
            }
            _ => false,
        }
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

    /// Records the connection state of `session`. Returns whether anything
    /// shown changed.
    pub fn set_state(&mut self, session: SessionId, state: &ConnectionState) -> bool {
        let badge = ConnectionBadge::from(state);
        let Some(e) = self.entries.iter_mut().find(|e| e.session == Some(session)) else {
            return false;
        };
        e.reached |= badge == ConnectionBadge::Connected
            || matches!(state, ConnectionState::Unreadable { .. });
        e.counts |= e.reached;
        let lost = if e.counts { lost_of(state) } else { None };
        let ended = match state {
            ConnectionState::Terminal(r) => Some(SessionEnd::from(*r)),
            _ => None,
        };
        let certificate = match state {
            ConnectionState::Paused(pending) => Some(pending),
            _ => None,
        };
        let missed = match state {
            // The try that runs now has not failed yet.
            ConnectionState::Connecting { .. } => e.missed,
            ConnectionState::Reconnecting { why, .. } => *why,
            _ => None,
        };
        let changed = (e.badge, e.lost, e.ended, e.certificate.as_ref(), e.missed)
            != (badge, lost, ended, certificate, missed);
        e.missed = missed;
        e.badge = badge;
        e.lost = lost;
        e.ended = ended;
        e.certificate = certificate.cloned();
        changed
    }

    /// Records whether a filter answers instead of `session`'s server.
    /// Returns whether it changed.
    pub fn set_filtered(&mut self, session: SessionId, on: bool) -> bool {
        let entry = self.entries.iter_mut().find(|e| e.session == Some(session));
        entry.is_some_and(|e| std::mem::replace(&mut e.filtered, on) != on)
    }

    /// The user answered `session`'s certificate question: it goes, and
    /// comes back when the server still shows a certificate that is not
    /// trusted.
    pub fn certificate_answered(&mut self, session: SessionId) -> bool {
        match self.entries.iter_mut().find(|e| e.session == Some(session)) {
            Some(e) if e.certificate.is_some() => {
                e.certificate = None;
                e.badge = ConnectionBadge::Connecting;
                true
            }
            _ => false,
        }
    }

    /// The session ended: its server leaves the bar. When it was the active
    /// one, the next server becomes active, else the one before it.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        let Some(at) = self.entries.iter().position(|e| e.session == Some(session)) else {
            return false;
        };
        self.entries.remove(at);
        self.active = self
            .active
            .map(|a| if a > at { a - 1 } else { a })
            .map(|a| a.min(self.entries.len().saturating_sub(1)))
            .filter(|_| !self.entries.is_empty());
        true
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
        assert!(l.entries().is_empty() && l.active().is_none());

        let ids = [5, 6, 7].map(|n| SessionId::new(n).unwrap());
        for id in ids {
            l.signed_in(&format!("s{}", id.get()), "s", id);
        }
        let active = |l: &ServerList| l.active().and_then(|e| e.session);
        l.activate(ids[1]);
        l.session_ended(ids[0]);
        assert_eq!(active(&l), Some(ids[1]), "another tab closed");
        l.session_ended(ids[1]);
        assert_eq!(active(&l), Some(ids[2]), "the next one takes over");
    }

    /// The servers of a launch come in any order: the tabs stand in the
    /// order of the saved list, and none takes the place of the one shown.
    #[test]
    fn a_launch_fills_the_tabs_in_the_saved_order() {
        let ids = [1, 2, 3].map(|n| SessionId::new(n).unwrap());
        let order: Vec<Arc<str>> = ["a", "b", "c"].map(Arc::from).to_vec();
        let mut l = ServerList::new();
        l.signed_in_behind("c", "c", ids[2], &order);
        assert_eq!(l.active().unwrap().session, Some(ids[2]));
        l.signed_in_behind("a", "a", ids[0], &order);
        l.signed_in_behind("b", "b", ids[1], &order);
        let keys: Vec<&str> = l.entries().iter().map(|e| &*e.key).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        assert_eq!(l.active().unwrap().session, Some(ids[2]));

        l.wait_for(ids[1]);
        let b = l.entry(ids[1]).unwrap();
        assert_eq!((b.lost, b.reached), (Some(Lost::Dialling), false));
        assert_eq!(l.entry(ids[0]).unwrap().lost, None);
        let dialling = ConnectionState::Connecting {
            attempt: owncord_client::types::AttemptId(1),
        };
        l.set_state(ids[1], &dialling);
        assert_eq!(l.entry(ids[1]).unwrap().lost, Some(Lost::Dialling));
        l.set_state(ids[0], &dialling);
        assert_eq!(l.entry(ids[0]).unwrap().lost, None, "its first sign-in");
    }

    #[test]
    fn an_end_and_a_certificate_show_until_the_session_goes_on() {
        let s = SessionId::new(3).unwrap();
        let mut l = ServerList::new();
        l.signed_in("chat.example", "chat.example", s);
        let epoch = |client, server, min| TerminalReason::EpochUnsupported {
            client,
            server,
            min,
        };
        for (reason, end) in [
            (TerminalReason::AuthFailed, SessionEnd::SignedOut),
            (TerminalReason::SessionReplaced, SessionEnd::Elsewhere),
            (TerminalReason::Banned, SessionEnd::Banned),
            (TerminalReason::SignInTimedOut, SessionEnd::NoAnswer),
            (epoch(2, 3, 3), SessionEnd::AppTooOld),
            (epoch(3, 2, 2), SessionEnd::ServerTooOld),
            (epoch(2, 0, 0), SessionEnd::Incompatible),
        ] {
            assert!(l.set_state(s, &ConnectionState::Terminal(reason)));
            assert_eq!(l.entry(s).unwrap().ended, Some(end));
        }
        assert!(!l.set_state(s, &ConnectionState::Terminal(epoch(2, 0, 0))));
        // A new session on the server starts over.
        let next = SessionId::new(4).unwrap();
        l.signed_in("chat.example", "chat.example", next);
        assert_eq!(l.active().unwrap().ended, None);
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
            why: None,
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
        assert_eq!(l.active().unwrap().missed, None, "no try failed yet");
        // Why a try failed stays until the next one worked.
        let failed = ConnectionState::Reconnecting {
            failures: 2,
            retry_at: at,
            why: Some(Unreached::Offline),
            can_retry_now: true,
        };
        assert!(l.set_state(s, &failed));
        let attempt = AttemptId(3);
        assert!(l.set_state(s, &ConnectionState::Connecting { attempt }));
        assert_eq!(l.active().unwrap().missed, Some(Unreached::Offline));
        assert!(l.set_state(
            s,
            &ConnectionState::Connected {
                attempt: AttemptId(2),
                restart_at: None,
            }
        ));
        assert_eq!(l.active().unwrap().lost, None);
        assert_eq!(l.active().unwrap().missed, None);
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
