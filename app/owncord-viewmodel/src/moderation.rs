//! When something of moderation changed in a session: the Moderation Center,
//! the warnings and the user's account standing read again. Nothing of what
//! they read is kept here.

use std::collections::HashMap;

use owncord_client::types::{Delta, DeltaKind, ModerationChanges, SessionId};

/// The change counters per session.
#[derive(Debug, Default)]
pub struct ModerationSignals {
    sessions: HashMap<SessionId, ModerationChanges>,
    /// What the user changed about their own standing here.
    here: HashMap<SessionId, u64>,
}

impl ModerationSignals {
    /// The counters of `session`; two equal answers mean nothing changed
    /// between them.
    pub fn changes(&self, session: SessionId) -> ModerationChanges {
        let mut changes = self.sessions.get(&session).copied().unwrap_or_default();
        changes.own += self.here.get(&session).copied().unwrap_or_default();
        changes
    }

    /// The user changed their own standing on `session` (a warning
    /// acknowledged): the server sends no frame for that.
    pub fn own_changed(&mut self, session: SessionId) {
        if self.sessions.contains_key(&session) {
            *self.here.entry(session).or_default() += 1;
        }
    }

    /// Applies `delta`; `true` when a counter moved.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        match &delta.kind {
            DeltaKind::ModerationChanged { changes } => {
                self.sessions.insert(delta.session_id, *changes) != Some(*changes)
            }
            DeltaKind::SessionEnded => {
                self.here.remove(&delta.session_id);
                self.sessions.remove(&delta.session_id).is_some()
            }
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
        let changes = ModerationChanges {
            reports: 3,
            appeals: 1,
            ..ModerationChanges::default()
        };
        let moved = delta(a, DeltaKind::ModerationChanged { changes });
        let mut q = ModerationSignals::default();
        assert!(q.apply(&moved));
        assert!(!q.apply(&moved), "the same numbers again are no change");
        assert_eq!(
            (q.changes(a), q.changes(b)),
            (changes, ModerationChanges::default())
        );
        q.own_changed(a);
        q.own_changed(b);
        assert_eq!((q.changes(a).own, q.changes(b).own), (1, 0));
        assert!(q.apply(&delta(a, DeltaKind::SessionEnded)));
        assert_eq!(q.changes(a), ModerationChanges::default());
    }
}
