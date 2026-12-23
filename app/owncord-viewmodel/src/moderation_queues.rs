//! When the moderation queues of a session changed: an open Moderation
//! Center reads them again. Nothing of the queues is kept here.

use std::collections::HashMap;

use owncord_client::types::{Delta, DeltaKind, QueueChanges, SessionId};

/// The change counters per session.
#[derive(Debug, Default)]
pub struct ModerationQueues {
    sessions: HashMap<SessionId, QueueChanges>,
}

impl ModerationQueues {
    /// The counters of `session`; two equal answers mean nothing changed
    /// between them.
    pub fn changes(&self, session: SessionId) -> QueueChanges {
        self.sessions.get(&session).copied().unwrap_or_default()
    }

    /// Applies `delta`; `true` when a counter moved.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        match &delta.kind {
            DeltaKind::ModerationQueuesChanged { changes } => {
                self.sessions.insert(delta.session_id, *changes) != Some(*changes)
            }
            DeltaKind::SessionEnded => self.sessions.remove(&delta.session_id).is_some(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::Rev;

    use super::*;

    #[test]
    fn counters_are_per_session_and_end_with_it() {
        let (a, b) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let delta = |session_id, kind| Delta {
            session_id,
            rev: Rev(1),
            kind,
        };
        let changes = QueueChanges {
            reports: 3,
            appeals: 1,
        };
        let moved = delta(a, DeltaKind::ModerationQueuesChanged { changes });
        let mut q = ModerationQueues::default();
        assert!(q.apply(&moved));
        assert!(!q.apply(&moved), "the same numbers again are no change");
        assert_eq!(
            (q.changes(a), q.changes(b)),
            (changes, QueueChanges::default())
        );
        assert!(q.apply(&delta(a, DeltaKind::SessionEnded)));
        assert_eq!(q.changes(a), QueueChanges::default());
    }
}
