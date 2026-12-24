//! `ForumActions` over `ClientHandle`, and the forum view and its part of Edit
//! Channel for the server shell: the two features do not know each other.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::{ChatActions as _, ContentParts};
use feat_forums::{ForumActions, ForumSettingsView};
use gpui::{App, AppContext as _, Entity, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::forums::{ForumSettings, ForumSettingsError};
use owncord_client::types::{ChannelId, NewPost, PostOutcome, SessionId, ThreadPage, ThreadQuery};
use owncord_client::uploads::PostFiles;
use owncord_client::{ClientHandle, SettingsStore};
use owncord_viewmodel::{MainContent, ViewModels};
use tokio::sync::mpsc;

use crate::chat::ClientChat;

/// The production forum actions.
pub struct ClientForums(pub ClientHandle, pub ClientChat);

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

    fn save_settings(
        &self,
        session: SessionId,
        forum: ChannelId,
        settings: ForumSettings,
        cx: &mut App,
    ) -> Task<Result<(), ForumSettingsError>> {
        let answer = self.0.save_forum_settings(session, forum, settings);
        let answer = spawn_tokio(cx, answer);
        cx.background_spawn(async move {
            let answer = answer.await.unwrap_or(Err(ForumSettingsError::Failed));
            answer.inspect_err(|e| tracing::warn!(error = %e, "forum settings not saved"))
        })
    }
}

/// What the shell shows in place of a chat, and in Edit Channel for a forum.
pub fn content(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    chat: ClientChat,
    cx: &mut App,
) -> ContentParts {
    parts(models, Rc::new(ClientForums(client.clone(), chat)), cx)
}

/// [`content`] over `actions`.
pub fn parts(
    models: &Entity<ViewModels>,
    actions: Rc<dyn ForumActions>,
    cx: &mut App,
) -> ContentParts {
    let forum = feat_forums::init(models, Rc::clone(&actions), cx);
    let models = models.clone();
    ContentParts::default()
        .with(MainContent::Forum, forum)
        .with_forum_settings(Rc::new(move |session, forum, window, cx| {
            let (actions, at) = (Rc::clone(&actions), (session, forum));
            let view = ForumSettingsView::open(&models, actions, at, window, cx)?;
            Some(feat_chat::ForumSettings {
                view: view.clone().into(),
                unsaved: Rc::new(move |cx| view.read(cx).unsaved()),
            })
        }))
}
