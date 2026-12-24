//! The waiting DM message requests per session (design UI-12, D-136): the
//! Direct panel's Requests tab and the Direct button's count read them
//! here. Core sends the whole list of *waiting* requests, newest first, on
//! every change, so a request that was decided anywhere is simply absent.
//!
//! A sibling of [`crate::DirectMessages`], not part of it: the DM list wakes
//! the tabs, the popup and the group dialogs, and a request arriving must
//! wake none of them; a request is not a DM until it is accepted.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{Delta, DeltaKind, DmRequestId, InboxState, RequestRow, SessionId};

/// The waiting requests, by session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DmRequests {
    sessions: HashMap<SessionId, Arc<[Arc<RequestRow>]>>,
    /// Where each session's list stands; `Reading` until core says so.
    inbox: HashMap<SessionId, InboxState>,
}

impl DmRequests {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `session`'s waiting requests, newest first.
    pub fn rows(&self, session: SessionId) -> &[Arc<RequestRow>] {
        self.sessions.get(&session).map_or(&[], |r| r)
    }

    /// How many requests wait in `session` (the Direct button's share).
    pub fn count(&self, session: SessionId) -> usize {
        self.rows(session).len()
    }

    /// Where `session`'s list stands.
    pub fn inbox(&self, session: SessionId) -> InboxState {
        self.inbox.get(&session).copied().unwrap_or_default()
    }

    /// One waiting request of `session`.
    pub fn get(&self, session: SessionId, id: DmRequestId) -> Option<&Arc<RequestRow>> {
        self.rows(session).iter().find(|r| r.id == id)
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::DmRequestsChanged { requests } => {
                if self.sessions.get(&session).map_or(&[][..], |r| &r[..]) == &requests[..] {
                    return false;
                }
                if requests.is_empty() {
                    self.sessions.remove(&session);
                } else {
                    self.sessions.insert(session, Arc::clone(requests));
                }
                true
            }
            DeltaKind::DmInboxChanged { state } => {
                self.inbox.insert(session, *state).unwrap_or_default() != *state
            }
            DeltaKind::SessionEnded => {
                let inbox = self.inbox.remove(&session).is_some();
                self.sessions.remove(&session).is_some() || inbox
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{ChannelId, RequestSender, Rev, UserId};

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn row(id: i64, name: &str) -> Arc<RequestRow> {
        Arc::new(RequestRow {
            id: DmRequestId::new(id).unwrap(),
            channel: ChannelId::new(100 + id).unwrap(),
            sender: RequestSender {
                id: UserId::new(10 + id).unwrap(),
                username: Arc::from(name),
                display_name: Arc::from(""),
            },
            preview: None,
            created_at: Arc::from(""),
        })
    }

    fn changed(session: SessionId, rows: Vec<Arc<RequestRow>>) -> Delta {
        Delta {
            session_id: session,
            rev: Rev::default(),
            kind: DeltaKind::DmRequestsChanged {
                requests: rows.into(),
            },
        }
    }

    #[test]
    fn the_list_is_kept_per_session_and_the_last_write_wins() {
        let mut r = DmRequests::new();
        let both = vec![row(2, "bob"), row(1, "ann")];
        assert!(r.apply(&changed(s(1), both.clone())));
        assert!(!r.apply(&changed(s(1), both)), "the same list is no change");
        assert_eq!(r.count(s(1)), 2);
        assert_eq!(r.count(s(2)), 0, "another session has its own list");
        let ids: Vec<i64> = r.rows(s(1)).iter().map(|x| x.id.get()).collect();
        assert_eq!(ids, [2, 1], "core's order is kept");
        assert!(r.get(s(1), DmRequestId::new(1).unwrap()).is_some());

        // A frame that removed one: the whole new list replaces the old.
        assert!(r.apply(&changed(s(1), vec![row(2, "bob")])));
        assert!(r.get(s(1), DmRequestId::new(1).unwrap()).is_none());
        // Emptied, and the empty list again is no change.
        assert!(r.apply(&changed(s(1), vec![])));
        assert!(!r.apply(&changed(s(1), vec![])));
        assert_eq!(r.count(s(1)), 0);
    }

    #[test]
    fn an_ended_session_forgets_its_requests() {
        let mut r = DmRequests::new();
        r.apply(&changed(s(1), vec![row(1, "ann")]));
        r.apply(&changed(s(2), vec![row(5, "cy")]));
        let ended = Delta {
            session_id: s(1),
            rev: Rev::default(),
            kind: DeltaKind::SessionEnded,
        };
        assert!(r.apply(&ended));
        assert!(!r.apply(&ended), "nothing left to forget");
        assert_eq!(r.count(s(1)), 0);
        assert_eq!(r.count(s(2)), 1, "other sessions stay");
    }
}
