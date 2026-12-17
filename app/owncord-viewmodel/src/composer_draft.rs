//! `ComposerDrafts`: the unsent text of each conversation (section 4.7).
//!
//! Local edits only: the composer owns the live text and parks it here when
//! the user leaves a conversation, then takes it back on return. Nothing
//! observes this entity, so a keystroke never wakes another view. Drafts
//! belong to one sign-in: a `SessionEnded` drops that session's drafts, so
//! text typed under one account never shows under the next. Keeping drafts
//! across restarts (the sealed drafts file, D-17) builds on this type later.

use std::collections::HashMap;

use owncord_client::types::{ChannelId, SessionId};

/// The conversation a draft belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DraftKey {
    /// The sign-in the conversation was opened under.
    pub session: SessionId,
    /// The channel or DM conversation.
    pub channel: ChannelId,
}

/// Unsent composer text per conversation.
#[derive(Debug, Default)]
pub struct ComposerDrafts {
    drafts: HashMap<DraftKey, String>,
}

impl ComposerDrafts {
    /// No drafts.
    pub fn new() -> Self {
        Self::default()
    }

    /// The draft of `key`, empty when there is none.
    pub fn get(&self, key: DraftKey) -> &str {
        self.drafts.get(&key).map_or("", String::as_str)
    }

    /// Parks `text` as the draft of `key`; text that is only whitespace
    /// removes the draft.
    pub fn set(&mut self, key: DraftKey, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key, text);
        }
    }

    /// Removes and returns the draft of `key` (the composer takes it back).
    pub fn take(&mut self, key: DraftKey) -> String {
        self.drafts.remove(&key).unwrap_or_default()
    }

    /// Drops every draft of `session` (its sign-in ended). Returns whether
    /// any was dropped.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        let before = self.drafts.len();
        self.drafts.retain(|k, _| k.session != session);
        self.drafts.len() != before
    }

    /// Drops the draft of a channel that no longer exists.
    pub fn channel_removed(&mut self, session: SessionId, channel: ChannelId) -> bool {
        self.drafts.remove(&DraftKey { session, channel }).is_some()
    }

    /// How many conversations have a draft.
    pub fn len(&self) -> usize {
        self.drafts.len()
    }

    /// Whether no conversation has a draft.
    pub fn is_empty(&self) -> bool {
        self.drafts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: u64, c: i64) -> DraftKey {
        DraftKey {
            session: SessionId::new(s).unwrap(),
            channel: ChannelId::new(c).unwrap(),
        }
    }

    #[test]
    fn a_draft_comes_back_once() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "你好");
        assert_eq!(d.get(key(1, 10)), "你好");
        assert_eq!(d.take(key(1, 10)), "你好");
        assert_eq!(d.take(key(1, 10)), "");
        assert!(d.is_empty());
    }

    #[test]
    fn whitespace_removes_the_draft() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "hi");
        d.set(key(1, 10), " \n ");
        assert!(d.is_empty());
    }

    #[test]
    fn drafts_are_per_conversation_and_per_sign_in() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "a");
        d.set(key(1, 11), "b");
        d.set(key(2, 10), "c");
        assert_eq!(d.get(key(1, 11)), "b");
        assert!(d.session_ended(SessionId::new(1).unwrap()));
        assert_eq!(d.get(key(1, 10)), "");
        assert_eq!(d.get(key(2, 10)), "c");
        assert!(!d.session_ended(SessionId::new(1).unwrap()));
    }

    #[test]
    fn a_removed_channel_loses_its_draft() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "a");
        assert!(d.channel_removed(SessionId::new(1).unwrap(), ChannelId::new(10).unwrap()));
        assert!(!d.channel_removed(SessionId::new(1).unwrap(), ChannelId::new(10).unwrap()));
    }
}
