//! `ComposerDrafts`: the unsent text of each conversation (section 4.7).
//!
//! Local edits only: the composer owns the live text and parks it here when
//! the user leaves a conversation, then takes it back on return. Nothing
//! observes this entity, so a keystroke never wakes another view. Drafts
//! belong to one sign-in: a `SessionEnded` drops that session's drafts, so
//! text typed under one account never shows under the next. Keeping drafts
//! across restarts (the sealed drafts file, D-17) builds on this type later.

use std::collections::{HashMap, HashSet};

use owncord_client::types::{ChannelId, SessionId};

use crate::autocomplete::PickedMention;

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
    /// The mentions picked in each draft (sent as id tokens).
    picks: HashMap<DraftKey, Vec<PickedMention>>,
    /// Sessions that ended (ids are never reused): text parked for them
    /// after the end, by a view that has not caught up yet, is dropped.
    ended: HashSet<SessionId>,
    /// Channels that were removed, for the same reason.
    removed: HashSet<DraftKey>,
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
        if text.trim().is_empty()
            || self.ended.contains(&key.session)
            || self.removed.contains(&key)
        {
            self.drafts.remove(&key);
            self.picks.remove(&key);
        } else {
            self.drafts.insert(key, text);
        }
    }

    /// Parks the mentions picked in the draft of `key`; kept only while the
    /// draft is.
    pub fn set_picks(&mut self, key: DraftKey, picks: Vec<PickedMention>) {
        if picks.is_empty() || !self.drafts.contains_key(&key) {
            self.picks.remove(&key);
        } else {
            self.picks.insert(key, picks);
        }
    }

    /// Removes and returns the mentions picked in the draft of `key`.
    pub fn take_picks(&mut self, key: DraftKey) -> Vec<PickedMention> {
        self.picks.remove(&key).unwrap_or_default()
    }

    /// Removes and returns the draft of `key` (the composer takes it back).
    pub fn take(&mut self, key: DraftKey) -> String {
        self.drafts.remove(&key).unwrap_or_default()
    }

    /// Drops every draft of `session` (its sign-in ended). Returns whether
    /// any was dropped.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        self.ended.insert(session);
        self.removed.retain(|k| k.session != session);
        let before = self.drafts.len();
        self.drafts.retain(|k, _| k.session != session);
        self.picks.retain(|k, _| k.session != session);
        self.drafts.len() != before
    }

    /// Drops the draft of a channel that no longer exists.
    pub fn channel_removed(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let key = DraftKey { session, channel };
        self.removed.insert(key);
        self.picks.remove(&key);
        self.drafts.remove(&key).is_some()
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
    fn picks_live_with_their_draft() {
        let pick = PickedMention {
            text: "@a".into(),
            token: "<@1>".into(),
        };
        let mut d = ComposerDrafts::new();
        d.set_picks(key(1, 10), vec![pick.clone()]);
        assert!(d.take_picks(key(1, 10)).is_empty(), "no draft, no picks");
        d.set(key(1, 10), "@a hi");
        d.set_picks(key(1, 10), vec![pick.clone()]);
        assert_eq!(d.take_picks(key(1, 10)), std::slice::from_ref(&pick));
        d.set_picks(key(1, 10), vec![pick.clone()]);
        d.session_ended(SessionId::new(1).unwrap());
        assert!(d.take_picks(key(1, 10)).is_empty());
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

    // Edge case: the composer parks its text after the router already
    // dropped the drafts (it hears of the end or the removal later).
    #[test]
    fn text_parked_after_the_end_is_dropped() {
        let mut d = ComposerDrafts::new();
        d.session_ended(SessionId::new(1).unwrap());
        d.set(key(1, 10), "late");
        d.channel_removed(SessionId::new(2).unwrap(), ChannelId::new(20).unwrap());
        d.set(key(2, 20), "late");
        assert!(d.is_empty());
        d.set(key(2, 21), "kept");
        assert_eq!(d.get(key(2, 21)), "kept");
    }
}
