//! `feat-forums` (L5): a forum channel in the main pane (`docs/design/
//! UI-92.md`): its posts in four layouts, their order and tag filter, and
//! the forum's guidelines; New Post (`docs/design/UI-93.md`); and the
//! forum's settings (`docs/design/UI-94.md`). A post opens in
//! the shell's thread column.
//!
//! The server shell shows the view in place of the chat (D-330); it does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel`'s `ForumPages` and `owncord-client`).

mod bar;
mod foot;
mod names;
mod new_post;
mod post;
mod rows;
mod settings;
pub mod view;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyView, App, AppContext as _, Entity, Task, Window};
use owncord_client::forums::{ForumSettings, ForumSettingsError};
use owncord_client::settings::registry;
use owncord_client::types::{ChannelId, NewPost, PostOutcome, SessionId, ThreadPage, ThreadQuery};
use owncord_client::uploads::PostFiles;
use owncord_client::{GroupValues, SettingGroup, SettingValue, SettingsStore};
use owncord_ui::OverlayHost;
use owncord_viewmodel::{ForumChoices, ForumLayout, ViewModels};
use tokio::sync::mpsc;

pub use new_post::NewPostDialog;
pub use settings::ForumSettingsView;
pub use view::ForumView;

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

/// Builds the view, once per window.
pub type Build = Rc<dyn Fn(&Entity<OverlayHost>, &mut Window, &mut App) -> AnyView>;

/// Follows the forum settings and returns the forum view for the main pane.
pub fn init(models: &Entity<ViewModels>, actions: Rc<dyn ForumActions>, cx: &mut App) -> Build {
    follow_choices(&actions.store(), models, cx);
    let models = models.clone();
    Rc::new(move |overlay, _, cx| {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        cx.new(|cx| ForumView::new(models, actions, overlay.downgrade(), cx))
            .into()
    })
}

fn choices(values: &GroupValues) -> ForumChoices {
    ForumChoices {
        layout: ForumLayout::of_id(values.text(registry::FORUM_LAYOUT)).unwrap_or_default(),
        guidelines: values.bool(registry::FORUM_GUIDELINES),
    }
}

/// Keeps the view model's choices as the settings have them.
fn follow_choices(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::TextImages);
    let first = choices(&rx.borrow());
    models.update(cx, |m, cx| m.set_forum_choices(first, cx));
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            let now = choices(&rx.borrow_and_update());
            let gone = models.update(cx, |m, cx| m.set_forum_choices(now, cx));
            if gone.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// Keeps one of the choices.
fn keep(actions: &Rc<dyn ForumActions>, key: &'static str, value: SettingValue) {
    // The key is one of the registry's and takes this value.
    actions.store().set(key, value).ok();
}
