//! Privacy & safety: who may start a direct message and the blocked users
//! list (D-147). The server owns both: the page shows what it last said,
//! and a refused change goes back to that.

use owncord_client::types::{SessionId, UserId};
use owncord_client::{DmPrivacy, PrivacyError};
use owncord_ui::Key;

/// Where a list or the switches stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load<T> {
    /// Not asked yet.
    Idle,
    /// The request is out.
    Loading,
    /// What the server said last.
    Ready(T),
    /// This server does not offer it: the section is not shown.
    Unavailable,
    /// The request failed; Retry asks again.
    Failed,
}

/// The page's state for one session.
#[derive(Debug, Clone)]
pub struct PrivacyState {
    /// The session the state belongs to.
    pub session: Option<SessionId>,
    /// Which load this is: a reply from an earlier visit or session (same
    /// id after a close and reopen, or A to B to A) carries another one and
    /// is dropped.
    pub generation: u64,
    /// The DM switches.
    pub dm: Load<DmPrivacy>,
    /// A change is out.
    pub saving: bool,
    /// Why the last change failed.
    pub dm_problem: Option<Key>,
    /// The blocked users, in the server's order.
    pub blocks: Load<Vec<UserId>>,
    /// Unblocks that are out.
    pub unblocking: Vec<UserId>,
    /// Why the last unblock failed.
    pub blocks_problem: Option<Key>,
}

impl Default for PrivacyState {
    fn default() -> Self {
        Self {
            session: None,
            generation: 0,
            dm: Load::Idle,
            saving: false,
            dm_problem: None,
            blocks: Load::Idle,
            unblocking: Vec::new(),
            blocks_problem: None,
        }
    }
}

impl PrivacyState {
    /// Whether a reply for `session` from load `generation` still belongs.
    #[must_use]
    pub fn owns(&self, session: SessionId, generation: u64) -> bool {
        self.session == Some(session) && self.generation == generation
    }

    /// Fresh state for `session`, both parts loading, as load `generation`.
    #[must_use]
    pub fn loading(session: SessionId, generation: u64) -> Self {
        Self {
            session: Some(session),
            generation,
            dm: Load::Loading,
            blocks: Load::Loading,
            ..Self::default()
        }
    }

    /// The switches after a change of one.
    #[must_use]
    pub fn with_switch(current: DmPrivacy, which: DmSwitch, on: bool) -> DmPrivacy {
        let mut next = current;
        match which {
            DmSwitch::AllowMemberDms => next.allow_member_dms = on,
            DmSwitch::MessageRequests => next.message_requests = on,
        }
        next
    }
}

/// One of the two DM switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmSwitch {
    /// Allow direct messages from server members.
    AllowMemberDms,
    /// Message requests.
    MessageRequests,
}

/// What a load answer becomes.
#[must_use]
pub fn loaded<T>(result: Result<T, PrivacyError>) -> Load<T> {
    match result {
        Ok(v) => Load::Ready(v),
        Err(PrivacyError::Unavailable) => Load::Unavailable,
        Err(_) => Load::Failed,
    }
}

/// The line shown after a failed change.
#[must_use]
pub fn change_problem(e: &PrivacyError) -> Key {
    match e {
        PrivacyError::RateLimited => Key::PrivacyRateLimited,
        PrivacyError::Unconfirmed => Key::AccountUnconfirmed,
        _ => Key::PrivacySaveFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_the_server_lacks_hides_the_section() {
        assert_eq!(
            loaded::<u8>(Err(PrivacyError::Unavailable)),
            Load::Unavailable
        );
        assert_eq!(loaded::<u8>(Err(PrivacyError::Failed)), Load::Failed);
        assert_eq!(loaded::<u8>(Ok(3)), Load::Ready(3));
        assert_eq!(
            change_problem(&PrivacyError::RateLimited),
            Key::PrivacyRateLimited
        );
    }
}
