//! Where a click on each notice leads.

use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::SessionId;

use crate::event::NoticeTarget;

/// How many notice targets a click can still reach, newest kept.
pub const REMEMBERED_TARGETS: usize = owncord_platform::notify::REMEMBERED_NOTICES;

/// One live notice: its tag's key, the token in its link and where a click
/// leads.
#[derive(Debug)]
struct Live {
    key: Arc<str>,
    token: String,
    target: NoticeTarget,
}

/// Where a click on each live notice leads, newest last.
#[derive(Debug, Default)]
pub(super) struct Targets(Mutex<Vec<Live>>);

impl Targets {
    pub(super) fn remember(&self, key: Arc<str>, token: String, target: NoticeTarget) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|n| n.key != key);
        all.push(Live { key, token, target });
        if all.len() > REMEMBERED_TARGETS {
            all.remove(0);
        }
    }

    pub(super) fn forget(&self, key: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|n| &*n.key != key);
    }

    /// Forgets the notices of `session` and gives their keys.
    pub(super) fn forget_session(&self, session: SessionId) -> Vec<Arc<str>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let gone = all.extract_if(.., |n| n.target.session == session);
        gone.map(|n| n.key).collect()
    }

    pub(super) fn get(&self, key: &str) -> Option<NoticeTarget> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|n| &*n.key == key)
            .map(|n| n.target.clone())
    }

    pub(super) fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|n| n.token == token)
            .map(|n| n.target.clone())
    }
}
