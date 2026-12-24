//! The threads each session knows (UI-31): the whole set core sends as
//! `DeltaKind::ThreadsChanged`, kept per session for the starter chip and
//! the thread panel.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, MessageId, SessionId, ThreadRow};

use crate::parse_rfc3339;
use crate::revision::Revision;

/// The threads per session.
#[derive(Debug, Default, Clone)]
pub struct ThreadList {
    by_session: HashMap<SessionId, Arc<[Arc<ThreadRow>]>>,
    revs: HashMap<SessionId, Revision>,
}

impl ThreadList {
    /// No threads.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the set of `session` (the delta is the whole set).
    pub fn set(&mut self, session: SessionId, threads: Arc<[Arc<ThreadRow>]>) {
        self.by_session.insert(session, threads);
        self.revs.entry(session).or_default().bump();
    }

    /// Changes with every change of `session`'s threads.
    pub(crate) fn rev(&self, session: SessionId) -> Revision {
        self.revs.get(&session).copied().unwrap_or_default()
    }

    /// Every thread known of `session`.
    pub fn all(&self, session: SessionId) -> &[Arc<ThreadRow>] {
        self.by_session.get(&session).map_or(&[], |l| l)
    }

    /// Thread `id` of `session`.
    pub fn get(&self, session: SessionId, id: ChannelId) -> Option<&Arc<ThreadRow>> {
        self.by_session.get(&session)?.iter().find(|t| t.id == id)
    }

    /// The thread started on `message` of `session`.
    pub fn of_starter(&self, session: SessionId, message: MessageId) -> Option<&Arc<ThreadRow>> {
        self.by_session
            .get(&session)?
            .iter()
            .find(|t| t.starter == Some(message))
    }

    /// The open threads of `parent` the viewer follows, the one with the
    /// newest reply first.
    pub fn followed(&self, session: SessionId, parent: ChannelId) -> Vec<Arc<ThreadRow>> {
        let mut out: Vec<Arc<ThreadRow>> = self
            .by_session
            .get(&session)
            .into_iter()
            .flat_map(|l| l.iter())
            .filter(|t| t.parent == parent && !t.archived && t.following == Some(true))
            .cloned()
            .collect();
        let at = |t: &ThreadRow| {
            let time = t.last_message_at.as_deref().unwrap_or(&t.created_at);
            parse_rfc3339(time).unwrap_or_default()
        };
        out.sort_by(|a, b| at(b).cmp(&at(a)).then(b.id.cmp(&a.id)));
        out
    }

    /// Forgets an ended session.
    pub fn session_ended(&mut self, session: SessionId) {
        self.by_session.remove(&session);
        self.revs.remove(&session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::ThreadInfo;

    fn row(id: i64, starter: Option<i64>) -> Arc<ThreadRow> {
        let info: ThreadInfo = serde_json::from_value(serde_json::json!({
            "id": id, "parent_id": 1, "name": "t", "starter_message_id": starter,
            "archived": false, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 0, "created_at": "2026-12-19T10:00:00Z"
        }))
        .unwrap();
        Arc::new(ThreadRow::from_wire(&info, None))
    }

    #[test]
    fn threads_are_found_per_session_and_end_with_it() {
        let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let mut l = ThreadList::new();
        l.set(s1, Arc::from(vec![row(50, Some(9)), row(51, None)]));
        let t = ChannelId::new(50).unwrap();
        assert!(l.get(s1, t).is_some());
        assert!(l.get(s2, t).is_none());
        assert_eq!(
            l.of_starter(s1, MessageId::new(9).unwrap()).map(|t| t.id),
            Some(t)
        );
        l.session_ended(s1);
        assert!(l.get(s1, t).is_none());
    }
}
