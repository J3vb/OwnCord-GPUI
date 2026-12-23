//! The moderators' calls.

use super::*;

impl ClientHandle {
    /// The moderation calls of `session`; `None` as for [`Self::account`].
    pub fn moderation(&self, session: SessionId) -> Option<crate::moderation::Moderation> {
        let reg = lock(&self.inner.registry);
        let entry = reg.sessions.get(&session)?;
        Some(crate::moderation::Moderation::new(
            Arc::clone(entry.media.as_ref()?),
            entry.token.clone(),
        ))
    }
}
