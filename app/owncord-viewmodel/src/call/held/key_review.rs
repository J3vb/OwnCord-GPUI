//! A new key the user wants to look at from a notice (UI-193): the call it
//! came up in may be over.

use owncord_client::types::{PeerSecurity, SessionId};

use super::VoiceCall;

/// Whose key, and which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyReview {
    /// Their session.
    pub session: SessionId,
    /// The person and the key they used.
    pub peer: PeerSecurity,
}

impl VoiceCall {
    /// The user wants to look at the key of `review`.
    pub fn review_key(&mut self, review: KeyReview) {
        self.key_review = Some(review);
    }

    /// The key to show now, once.
    pub fn take_key_review(&mut self) -> Option<KeyReview> {
        self.key_review.take()
    }

    /// Whether there is one.
    pub fn has_key_review(&self) -> bool {
        self.key_review.is_some()
    }
}
