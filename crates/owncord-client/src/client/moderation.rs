//! The calls of moderators, and of those who invite people.

use super::*;

impl ClientHandle {
    /// The moderation calls of `session`; `None` as for [`Self::account`].
    pub fn moderation(&self, session: SessionId) -> Option<crate::moderation::Moderation> {
        Some(crate::moderation::Moderation::new(
            self.inner.rest_of(session)?,
        ))
    }

    /// The invite calls of `session`; `None` as for [`Self::account`].
    pub fn invites(&self, session: SessionId) -> Option<crate::invites::Invites> {
        Some(crate::invites::Invites::new(self.inner.rest_of(session)?))
    }
}
