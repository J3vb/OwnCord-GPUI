//! `ForumActions` over `ClientHandle`, and the forum view for the server
//! shell: the two features do not know each other.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::{ChatActions as _, ContentParts};
use feat_forums::ForumActions;
use gpui::{App, Entity, Task};
use owncord_client::types::{ChannelId, NewPost, PostOutcome, SessionId, ThreadPage, ThreadQuery};
use owncord_client::uploads::PostFiles;
use owncord_client::{ClientHandle, SettingsStore};
use owncord_viewmodel::{MainContent, ViewModels};
use tokio::sync::mpsc;

use crate::chat::ClientChat;

struct ClientForums(ClientHandle, ClientChat);

impl ForumActions for ClientForums {
    fn store(&self) -> Arc<SettingsStore> {
        self.0.settings()
    }

    fn load_posts(
        &self,
        session: SessionId,
        forum: ChannelId,
        query: ThreadQuery,
        cx: &mut App,
    ) -> Task<Option<ThreadPage>> {
        self.1.load_threads(session, forum, query, cx)
    }

    fn create_post(
        &self,
        session: SessionId,
        post: NewPost,
    ) -> Option<mpsc::Receiver<PostOutcome>> {
        (self.0.create_post(session, post))
            .inspect_err(|e| tracing::warn!(error = %e, "post not sent"))
            .ok()
    }

    fn post_files(&self, session: SessionId, forum: ChannelId, again: bool) -> PostFiles {
        self.0.uploads().post_files(session, forum, again)
    }

    fn end_post(&self, session: SessionId, forum: ChannelId, keep: bool, skipped: &[String]) {
        self.0.uploads().end_post(session, forum, keep, skipped);
    }
}

/// What the shell shows in place of a chat.
pub fn content(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    chat: ClientChat,
    cx: &mut App,
) -> ContentParts {
    let forum = feat_forums::init(models, Rc::new(ClientForums(client.clone(), chat)), cx);
    ContentParts::default().with(MainContent::Forum, forum)
}
