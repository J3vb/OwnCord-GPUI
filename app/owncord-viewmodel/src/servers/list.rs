//! `ServerList`: the servers in the top bar (section 4.7), with a
//! connection badge for the live one.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Instant;

use owncord_client::types::{
    ConnectionState, PendingCert, SessionId, TerminalReason, Unreached, UserId,
};

use crate::revision::Revision;

mod launched;
mod lost;
mod shown;

use launched::Wait;
pub use launched::{KeptSignIn, Refusal};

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
    /// The app's own connection failed on something it did not expect.
    Failed,
}

impl From<TerminalReason> for SessionEnd {
    fn from(r: TerminalReason) -> Self {
        match r {
            TerminalReason::SessionReplaced => Self::Elsewhere,
            TerminalReason::Banned => Self::Banned,
            TerminalReason::SignInTimedOut => Self::NoAnswer,
            TerminalReason::Failed => Self::Failed,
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
    /// The server sent the session its channels and people.
    pub ready: bool,
    /// The session ended for good; it is closed once the user leaves its
    /// page.
    pub ended: Option<SessionEnd>,
    /// The server shows another certificate than the pinned one: the
    /// session waits for the user's decision.
    pub certificate: Option<PendingCert>,
    /// How many days it keeps messages (`0`: until they are deleted), once
    /// it said so.
    pub retention_days: Option<u32>,
    wait: Wait,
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
            ready: false,
            wait: Wait::default(),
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
            e.ready = false;
            e.wait = Wait::default();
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

    /// The count of the app's badge (the current client's `unreadBadge.ts`):
    /// each signed-in server's mentions plus what its open DMs add, as the
    /// user's mutes and levels leave them. Saturates.
    pub fn unread_badge(&self) -> u32 {
        let signed_in = self.entries.iter().filter(|e| e.session.is_some());
        signed_in.fold(0, |sum: u32, e| {
            sum.saturating_add(e.mentions).saturating_add(e.direct)
        })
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
        self.entry(session)?.user
    }

    /// Records the connection state of `session`. Returns whether anything
    /// shown changed.
    pub fn set_state(&mut self, session: SessionId, state: &ConnectionState) -> bool {
        let badge = ConnectionBadge::from(state);
        let Some(e) = self.entries.iter_mut().find(|e| e.session == Some(session)) else {
            return false;
        };
        if let Some(changed) = e.held(state) {
            return changed;
        }
        e.reached |= badge == ConnectionBadge::Connected
            || matches!(state, ConnectionState::Unreadable { .. });
        let lost = e.wait.news(e.reached, Lost::of(state));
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

    /// `session`'s server sent its channels and people. Returns whether that
    /// is new.
    pub fn set_ready(&mut self, session: SessionId) -> bool {
        let entry = self.entries.iter_mut().find(|e| e.session == Some(session));
        entry.is_some_and(|e| !std::mem::replace(&mut e.ready, true))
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

#[cfg(test)]
mod tests;
