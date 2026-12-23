//! `ForumActions` over `ClientHandle`, and the forum view for the server
//! shell: the two features do not know each other.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::{ChatActions as _, ContentParts};
use feat_forums::ForumActions;
use gpui::{App, Entity, Task};
use owncord_client::types::{ChannelId, SessionId, ThreadPage, ThreadQuery};
use owncord_client::{ClientHandle, SettingsStore};
use owncord_viewmodel::{MainContent, ViewModels};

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
