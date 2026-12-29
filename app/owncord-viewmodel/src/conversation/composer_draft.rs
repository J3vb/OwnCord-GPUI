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
use owncord_client::types::{
    ChannelId, ClientMessageId, MessageId, ReplyTo, SavedDraft, SessionId,
};

use crate::conversation::autocomplete::PickedMention;
use crate::conversation::forms::{Forms, PollForm, PostForm};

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
    /// Whether there is nothing to keep: no reply, no GIF, and no more than
    /// whitespace.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.reply.is_none() && self.gif.is_none() && self.text.trim().is_empty()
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
    /// Channels that were removed, for the same reason, until they are back.
    removed: HashSet<DraftKey>,
    /// Half-typed edits of sent messages: the text each was typed over and
    /// what it was changed to.
    edits: HashMap<(SessionId, MessageId), (String, String)>,
    /// Half-written moderation notes, by the report or appeal. They are not
    /// kept across restarts (D-320).
    notes: HashMap<(SessionId, String), String>,
    /// Half-written posts, polls and thread names.
    forms: Forms,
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

    fn is_gone(&self, key: DraftKey) -> bool {
        self.ended.contains(&key.session) || self.removed.contains(&key)
    }

    /// Parks `draft` as the draft of `key`; an empty one removes it.
    pub fn set(&mut self, key: DraftKey, draft: Draft) {
        if draft.is_empty() || self.is_gone(key) {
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

    /// Keeps `text`, typed for the report or appeal `item`; an empty one
    /// forgets it.
    pub fn keep_note(&mut self, session: SessionId, item: &str, text: String) {
        let key = (session, item.to_owned());
        if text.trim().is_empty() || self.ended.contains(&session) {
            self.notes.remove(&key);
        } else {
            self.notes.insert(key, text);
        }
    }

    /// What was typed for `item` and not sent, empty when there is nothing.
    pub fn note(&self, session: SessionId, item: &str) -> &str {
        let key = (session, item.to_owned());
        self.notes.get(&key).map_or("", String::as_str)
    }

    /// The server has `text`, sent for `item`: it is forgotten, unless
    /// something else was typed since.
    pub fn note_sent(&mut self, session: SessionId, item: &str, text: &str) {
        if self.note(session, item) == text {
            self.keep_note(session, item, String::new());
        }
    }

    /// Keeps the post written for the forum `at`; `false` when that is gone.
    pub fn keep_post(&mut self, at: DraftKey, form: PostForm) -> bool {
        let there = !self.is_gone(at);
        if there {
            self.forms.posts.insert(at, form);
        }
        there
    }

    /// Takes the kept post of the forum `at` back.
    pub fn take_post(&mut self, at: DraftKey) -> Option<PostForm> {
        self.forms.posts.remove(&at)
    }

    /// Keeps the poll written for the conversation `at`.
    pub fn keep_poll(&mut self, at: DraftKey, form: PollForm) {
        if !self.is_gone(at) {
            self.forms.polls.insert(at, form);
        }
    }

    /// Takes the kept poll of the conversation `at` back.
    pub fn take_poll(&mut self, at: DraftKey) -> Option<PollForm> {
        self.forms.polls.remove(&at)
    }

    /// The server has the poll sent as `id`: it is forgotten, also by a
    /// dialog that took it back already ([`Self::was_posted`]).
    pub fn poll_posted(&mut self, at: DraftKey, id: ClientMessageId) {
        let posted = |f: &PollForm| f.sent.as_ref().is_some_and(|(_, sent)| *sent == id);
        if self.forms.polls.get(&at).is_some_and(posted) {
            self.forms.polls.remove(&at);
        } else {
            self.forms.posted.insert(id);
        }
    }

    /// Whether the server took the poll `id` after a dialog had it back.
    pub fn was_posted(&self, id: ClientMessageId) -> bool {
        self.forms.posted.contains(&id)
    }

    /// Keeps the name written for a thread on `message` in `at`.
    pub fn keep_thread_name(&mut self, at: DraftKey, message: MessageId, name: String) {
        if !self.is_gone(at) {
            self.forms.threads.insert((at, message), name);
        }
    }

    /// Takes the kept name of a thread on `message` in `at` back.
    pub fn take_thread_name(&mut self, at: DraftKey, message: MessageId) -> Option<String> {
        self.forms.threads.remove(&(at, message))
    }

    /// Forgets the notes of `session`: the user may not moderate there any
    /// more.
    pub fn drop_notes(&mut self, session: SessionId) {
        self.notes.retain(|(s, _), _| *s != session);
    }

    /// Drops every draft of `session` (its sign-in ended). Returns whether
    /// any was dropped.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        self.ended.insert(session);
        self.removed.retain(|k| k.session != session);
        self.edits.retain(|(s, _), _| *s != session);
        self.drop_notes(session);
        self.forms.session_ended(session);
        let before = self.drafts.len();
        self.drafts.retain(|k, _| k.session != session);
        self.drafts.len() != before
    }

    /// Drops the draft of a channel that no longer exists.
    pub fn channel_removed(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let key = DraftKey { session, channel };
        self.removed.insert(key);
        self.forms.channel_removed(session, channel);
        self.drafts.remove(&key).is_some()
    }

    /// `session`'s channels or DMs were listed again: a removed one that
    /// `listed` has is back (a DM opened again, a channel shown again) and
    /// keeps its drafts from now on.
    pub fn channels_listed(&mut self, session: SessionId, listed: impl Fn(ChannelId) -> bool) {
        self.removed
            .retain(|k| k.session != session || !listed(k.channel));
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
    use owncord_client::types::PollDraft;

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
        let only_reply = Draft {
            gif: None,
            ..only_gif
        };
        d.set(key(1, 10), only_reply.clone());
        assert_eq!(d.take(key(1, 10)), only_reply);
        let nothing = Draft {
            reply: None,
            ..only_reply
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

    // Edge case: a view that has not heard of the sign-out yet.
    #[test]
    fn notes_wait_for_their_report_and_go_with_their_sign_in() {
        let (one, two) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let mut d = ComposerDrafts::new();
        d.keep_note(one, "a", "seen before".into());
        d.keep_note(two, "a", "other".into());
        assert_eq!((d.note(one, "a"), d.note(one, "b")), ("seen before", ""));
        d.keep_note(one, "a", " ".into());
        assert_eq!(d.note(one, "a"), "");
        d.session_ended(two);
        d.keep_note(two, "a", "late".into());
        assert_eq!(d.note(two, "a"), "");
        assert!(d.is_empty(), "no composer has a draft");
    }

    // Edge case: the window closes after the forum or the sign-in went.
    #[test]
    fn unfinished_forms_go_with_their_channel_and_sign_in() {
        let message = MessageId::new(9).unwrap();
        let (gone, left, other) = (key(1, 10), key(1, 11), key(2, 10));
        let keep = |d: &mut ComposerDrafts, at| {
            d.keep_thread_name(at, message, "plans".into());
            d.keep_poll(
                at,
                PollForm {
                    draft: PollDraft {
                        question: "Lunch?".into(),
                        answers: Vec::new(),
                        hours: 24,
                        multi: false,
                    },
                    sent: None,
                },
            );
            d.keep_post(at, PostForm::default())
        };
        let left_in = |d: &mut ComposerDrafts, at| {
            let name = d.take_thread_name(at, message).is_some();
            let poll = d.take_poll(at).is_some();
            assert_eq!((name, poll), (poll, d.take_post(at).is_some()));
            poll
        };
        let mut d = ComposerDrafts::new();
        for at in [gone, left, other] {
            assert!(keep(&mut d, at));
        }
        d.channel_removed(gone.session, gone.channel);
        assert!(!left_in(&mut d, gone) && !keep(&mut d, gone));
        assert!(left_in(&mut d, left), "and it comes back once");
        assert!(!left_in(&mut d, left));
        d.session_ended(other.session);
        assert!(!left_in(&mut d, other) && !keep(&mut d, other));
        assert!(!left_in(&mut d, other));
    }

    // Edge case: a closed DM is opened again under the same id.
    #[test]
    fn a_channel_that_is_back_keeps_its_drafts_again() {
        let (one, two) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let mut d = ComposerDrafts::new();
        for k in [key(1, 10), key(1, 11), key(2, 10)] {
            d.channel_removed(k.session, k.channel);
        }
        d.channels_listed(one, |c| c == key(1, 10).channel);
        for k in [key(1, 10), key(1, 11), key(2, 10)] {
            d.set(k, "again".to_owned().into());
        }
        assert_eq!(d.get(key(1, 10)), "again");
        assert_eq!(d.get(key(1, 11)), "", "still removed");
        assert_eq!(d.get(key(2, 10)), "", "another server's channel");
        d.channels_listed(two, |_| true);
        d.set(key(2, 10), "there".to_owned().into());
        assert_eq!(d.len(), 2);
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
