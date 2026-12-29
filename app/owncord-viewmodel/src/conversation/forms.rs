//! What was written in New Post, "Create a poll" and Create thread when the
//! window went to the tray (D-521). Like the notes of [`ComposerDrafts`] it
//! is not kept across restarts, and it goes with its sign-in or its channel.
//!
//! [`ComposerDrafts`]: super::composer_draft::ComposerDrafts

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use owncord_client::types::{
    ChannelId, ClientMessageId, MessageId, PollDraft, PostOutcome, SessionId, TagId,
};
use tokio::sync::mpsc;

use super::composer_draft::DraftKey;

/// Where the answers to one request for a post come in.
pub type PostAnswers = Rc<RefCell<mpsc::Receiver<PostOutcome>>>;

/// A post that was being written. Its files wait with the uploads of its
/// forum.
#[derive(Clone, Default)]
pub struct PostForm {
    /// The title.
    pub title: String,
    /// The message.
    pub message: String,
    /// The tags picked.
    pub tags: Vec<TagId>,
    /// How often it was sent.
    pub request: u64,
    /// The last request waits for its answer.
    pub sending: bool,
    /// The last request had no answer: the same post again names the same
    /// files.
    pub repeat: bool,
    /// A request without an answer may have made its post.
    pub maybe_made: bool,
    /// The requests by their number, for the answers still to come.
    pub answers: Vec<(u64, PostAnswers)>,
}

impl std::fmt::Debug for PostForm {
    /// Never what was written (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostForm")
            .field("sending", &self.sending)
            .finish_non_exhaustive()
    }
}

/// A poll that was being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollForm {
    /// The poll.
    pub draft: PollDraft,
    /// The poll sent last and its id: the same poll keeps it.
    pub sent: Option<(PollDraft, ClientMessageId)>,
}

/// The unfinished forms. The caller keeps nothing for a session that ended
/// or a channel that is gone.
#[derive(Debug, Default)]
pub(super) struct Forms {
    pub(super) posts: HashMap<DraftKey, PostForm>,
    pub(super) polls: HashMap<DraftKey, PollForm>,
    /// Polls that were posted after a dialog took them back.
    pub(super) posted: HashSet<ClientMessageId>,
    pub(super) threads: HashMap<(DraftKey, MessageId), String>,
}

impl Forms {
    fn retain(&mut self, keep: impl Fn(&DraftKey) -> bool) {
        self.posts.retain(|at, _| keep(at));
        self.polls.retain(|at, _| keep(at));
        self.threads.retain(|(at, _), _| keep(at));
    }

    pub(super) fn session_ended(&mut self, session: SessionId) {
        self.retain(|at| at.session != session);
    }

    pub(super) fn channel_removed(&mut self, session: SessionId, channel: ChannelId) {
        self.retain(|at| *at != DraftKey { session, channel });
    }
}
