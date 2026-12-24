//! What the forum view and its windows ask of the app.

use std::sync::Arc;

use gpui::{App, Task};
use owncord_client::SettingsStore;
use owncord_client::forums::{ForumSettings, ForumSettingsError};
use owncord_client::types::{ChannelId, NewPost, PostOutcome, SessionId, ThreadPage, ThreadQuery};
use owncord_client::uploads::PostFiles;
use tokio::sync::mpsc;

/// What the forum view asks of the app.
pub trait ForumActions: 'static {
    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// Reads a page of `forum`'s posts; `None` when it did not come. The
    /// session knows them by then.
    fn load_posts(
        &self,
        session: SessionId,
        forum: ChannelId,
        query: ThreadQuery,
        cx: &mut App,
    ) -> Task<Option<ThreadPage>>;

    /// Sends a post. The receiver says what became of it, and a late answer
    /// after "no answer"; `None` when it could not be sent.
    fn create_post(&self, session: SessionId, post: NewPost)
    -> Option<mpsc::Receiver<PostOutcome>>;

    /// The files of the post being written in `forum`: the draft of the
    /// forum channel. `again` for a post that had no answer.
    fn post_files(&self, session: SessionId, forum: ChannelId, again: bool) -> PostFiles;

    /// Ends that draft. With `keep` its files stay on the server, except the
    /// `skipped` ones.
    fn end_post(&self, session: SessionId, forum: ChannelId, keep: bool, skipped: &[String]);

    /// Replaces a forum's tags and rules.
    fn save_settings(
        &self,
        session: SessionId,
        forum: ChannelId,
        settings: ForumSettings,
        cx: &mut App,
    ) -> Task<Result<(), ForumSettingsError>>;
}
