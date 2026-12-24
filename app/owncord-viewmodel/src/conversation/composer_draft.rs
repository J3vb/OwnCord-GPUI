//! `ComposerDrafts`: the unsent text of each conversation (section 4.7).
//!
//! Local edits only: the composer owns the live text and parks it here when
//! the user leaves a conversation, then takes it back on return. Nothing
//! observes this entity, so a keystroke never wakes another view. Drafts
//! belong to one sign-in: a `SessionEnded` drops that session's drafts, so
//! text typed under one account never shows under the next. The composers
//! hand each change to the client too, which keeps it across restarts; the
//! sign-in puts what the last run left back in here ([`SavedDraft`]).

use std::collections::{HashMap, HashSet};

use owncord_client::gifs::Gif;
use owncord_client::types::{ChannelId, MessageId, ReplyTo, SavedDraft, SessionId};

use crate::conversation::autocomplete::PickedMention;

/// The conversation a draft belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DraftKey {
    /// The sign-in the conversation was opened under.
    pub session: SessionId,
    /// The channel or DM conversation.
    pub channel: ChannelId,
}

/// The message a draft replies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftReply {
    /// The message, and whether the reply pings its author.
    pub to: ReplyTo,
    /// Its author's name.
    pub name: String,
}

/// What a composer holds and has not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// The text.
    pub text: String,
    /// The mentions picked in it (sent as id tokens).
    pub picks: Vec<PickedMention>,
    /// The message it replies to.
    pub reply: Option<DraftReply>,
    /// The GIF that goes with it.
    pub gif: Option<Gif>,
}

impl Draft {
    /// Whether there is nothing to keep: no GIF, and no more than
    /// whitespace.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.gif.is_none() && self.text.trim().is_empty()
    }
}

impl From<String> for Draft {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

impl From<SavedDraft> for Draft {
    fn from(d: SavedDraft) -> Self {
        Self {
            text: d.text,
            picks: d
                .mentions
                .into_iter()
                .map(|(text, token)| PickedMention { text, token })
                .collect(),
            reply: d.reply.map(|(to, name)| DraftReply { to, name }),
            gif: d.gif,
        }
    }
}

impl From<Draft> for SavedDraft {
    fn from(d: Draft) -> Self {
        Self {
            text: d.text,
            mentions: d.picks.into_iter().map(|p| (p.text, p.token)).collect(),
            reply: d.reply.map(|r| (r.to, r.name)),
            gif: d.gif,
        }
    }
}

/// Unsent composer text per conversation.
#[derive(Debug, Default)]
pub struct ComposerDrafts {
    drafts: HashMap<DraftKey, Draft>,
    /// Sessions that ended (ids are never reused): text parked for them
    /// after the end, by a view that has not caught up yet, is dropped.
    ended: HashSet<SessionId>,
    /// Channels that were removed, for the same reason.
    removed: HashSet<DraftKey>,
    /// Half-typed edits of sent messages: the text each was typed over and
    /// what it was changed to.
    edits: HashMap<(SessionId, MessageId), (String, String)>,
}

impl ComposerDrafts {
    /// No drafts.
    pub fn new() -> Self {
        Self::default()
    }

    /// The draft text of `key`, empty when there is none.
    pub fn get(&self, key: DraftKey) -> &str {
        self.drafts.get(&key).map_or("", |d| d.text.as_str())
    }

    /// Parks `draft` as the draft of `key`; an empty one removes it.
    pub fn set(&mut self, key: DraftKey, draft: Draft) {
        if draft.is_empty() || self.ended.contains(&key.session) || self.removed.contains(&key) {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key, draft);
        }
    }

    /// Removes and returns the draft of `key` (the composer takes it back).
    pub fn take(&mut self, key: DraftKey) -> Draft {
        self.drafts.remove(&key).unwrap_or_default()
    }

    /// Keeps `content`, typed over `base`, for the next edit of `message`.
    pub fn keep_edit(
        &mut self,
        session: SessionId,
        message: MessageId,
        base: String,
        content: String,
    ) {
        if !self.ended.contains(&session) {
            self.edits.insert((session, message), (base, content));
        }
    }

    /// The kept edit of `message`, unless its text changed from `base` since.
    pub fn edit(&self, session: SessionId, message: MessageId, base: &str) -> Option<&str> {
        self.edits
            .get(&(session, message))
            .filter(|(over, _)| over == base)
            .map(|(_, content)| content.as_str())
    }

    /// Forgets the kept edit of `message`.
    pub fn drop_edit(&mut self, session: SessionId, message: MessageId) {
        self.edits.remove(&(session, message));
    }

    /// Drops every draft of `session` (its sign-in ended). Returns whether
    /// any was dropped.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        self.ended.insert(session);
        self.removed.retain(|k| k.session != session);
        self.edits.retain(|(s, _), _| *s != session);
        let before = self.drafts.len();
        self.drafts.retain(|k, _| k.session != session);
        self.drafts.len() != before
    }

    /// Drops the draft of a channel that no longer exists.
    pub fn channel_removed(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let key = DraftKey { session, channel };
        self.removed.insert(key);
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
        d.set(key(1, 10), "你好".to_owned().into());
        assert_eq!(d.get(key(1, 10)), "你好");
        assert_eq!(d.take(key(1, 10)).text, "你好");
        assert_eq!(d.take(key(1, 10)).text, "");
        assert!(d.is_empty());
    }

    #[test]
    fn picks_and_reply_live_with_their_draft_and_survive_saving() {
        let draft = Draft {
            text: "@a hi".into(),
            picks: vec![PickedMention {
                text: "@a".into(),
                token: "<@1>".into(),
            }],
            reply: Some(DraftReply {
                to: ReplyTo {
                    id: MessageId::new(9).unwrap(),
                    ping: true,
                },
                name: "ann".into(),
            }),
            gif: Gif::new("https://klipy.com/a.gif", "https://klipy.com/b.gif", ""),
        };
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), SavedDraft::from(draft.clone()).into());
        assert_eq!(d.take(key(1, 10)), draft);
        let only_gif = Draft {
            text: " ".into(),
            ..draft
        };
        d.set(key(1, 10), only_gif.clone());
        assert_eq!(d.take(key(1, 10)), only_gif);
        let nothing = Draft {
            gif: None,
            ..only_gif
        };
        d.set(key(1, 10), nothing);
        assert_eq!(d.take(key(1, 10)), Draft::default());
    }

    #[test]
    fn whitespace_removes_the_draft() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "hi".to_owned().into());
        d.set(key(1, 10), " \n ".to_owned().into());
        assert!(d.is_empty());
    }

    #[test]
    fn drafts_are_per_conversation_and_per_sign_in() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "a".to_owned().into());
        d.set(key(1, 11), "b".to_owned().into());
        d.set(key(2, 10), "c".to_owned().into());
        assert_eq!(d.get(key(1, 11)), "b");
        assert!(d.session_ended(SessionId::new(1).unwrap()));
        assert_eq!(d.get(key(1, 10)), "");
        assert_eq!(d.get(key(2, 10)), "c");
        assert!(!d.session_ended(SessionId::new(1).unwrap()));
    }

    #[test]
    fn a_removed_channel_loses_its_draft() {
        let mut d = ComposerDrafts::new();
        d.set(key(1, 10), "a".to_owned().into());
        assert!(d.channel_removed(SessionId::new(1).unwrap(), ChannelId::new(10).unwrap()));
        assert!(!d.channel_removed(SessionId::new(1).unwrap(), ChannelId::new(10).unwrap()));
    }

    // Edge case: the composer parks its text after the router already
    // dropped the drafts (it hears of the end or the removal later).
    #[test]
    fn text_parked_after_the_end_is_dropped() {
        let mut d = ComposerDrafts::new();
        d.session_ended(SessionId::new(1).unwrap());
        d.set(key(1, 10), "late".to_owned().into());
        d.channel_removed(SessionId::new(2).unwrap(), ChannelId::new(20).unwrap());
        d.set(key(2, 20), "late".to_owned().into());
        assert!(d.is_empty());
        d.set(key(2, 21), "kept".to_owned().into());
        assert_eq!(d.get(key(2, 21)), "kept");
    }
}
