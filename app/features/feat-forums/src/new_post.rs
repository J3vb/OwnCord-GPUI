//! New Post (UI-93): the title, the tags, the opening message and its
//! files, in a window over the shell. A refusal shows in place and keeps
//! what was written. The files are the draft of the forum channel while the
//! window is open.
//!
//! What it asks for, the checks and the words are those of J3vb/OwnCord
//! (AGPL-3.0): `Client/src/features/forums/NewPostDialog.ts`.

mod files;
mod view;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Subscription, WeakEntity,
    Window,
};
use owncord_client::types::{
    ChannelId, ChannelRow, MAX_MESSAGE_CHARS, MAX_THREAD_NAME_CHARS, NewPost, PostOutcome,
    SessionId, TagId, WsErrorCode, thread_name_is_valid,
};
use owncord_client::uploads::PostFiles;
use owncord_services::uploads::UploadDesk;
use owncord_ui::dialog::{close_later, present};
use owncord_ui::errors::refusal;
use owncord_ui::{
    ComposerEditor, ComposerEvent, FieldEvent, Key, OverlayHost, Text, TextField, Toast, ToastKind,
};
use owncord_viewmodel::{DraftKey, ViewModels};

use crate::ForumActions;
use crate::view::ForumView;

/// What an error is about; changing that takes the error away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Title,
    Tags,
    Files,
    Message,
    /// The post as a whole: the line stays until it is sent again.
    Post,
}

/// The New Post window.
pub struct NewPostDialog {
    view: WeakEntity<ForumView>,
    models: Entity<ViewModels>,
    actions: Rc<dyn ForumActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    forum: ChannelId,
    title: TextField,
    message: ComposerEditor,
    tags: Vec<TagId>,
    /// The first tag to pick, which gets the keyboard when one is missing.
    first_tag: FocusHandle,
    error: Option<(Part, Text)>,
    /// A request is out: nothing closes the window.
    sending: bool,
    /// Counts the requests, so a late answer is told from the last one's.
    request: u64,
    /// The last request had no answer: the same post again names the same
    /// files.
    repeat: bool,
    /// A request without an answer may have made its post, so its files
    /// stay on the server.
    maybe_made: bool,
    made: bool,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for NewPostDialog {
    /// Never what was written (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewPostDialog")
            .field("forum", &self.forum)
            .field("sending", &self.sending)
            .finish_non_exhaustive()
    }
}

fn why(code: Option<WsErrorCode>) -> Key {
    refusal(
        code,
        &[
            (WsErrorCode::BadRequest, Key::ForumPostRejected),
            (WsErrorCode::Forbidden, Key::ForumPostForbidden),
            (WsErrorCode::NotFound, Key::ForumPostGone),
            (WsErrorCode::RateLimited, Key::ForumPostRateLimited),
            (WsErrorCode::SlowMode, Key::ForumPostSlowMode),
            (WsErrorCode::TimedOut, Key::ForumPostTimedOut),
            (WsErrorCode::Conflict, Key::ForumPostConflict),
        ],
        Key::ForumPostFailed,
    )
}

impl NewPostDialog {
    /// Opens the window for `forum` over `host`.
    pub(crate) fn open(
        view: &ForumView,
        weak: WeakEntity<ForumView>,
        (session, forum): (SessionId, ChannelId),
        host: &Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let title = TextField::new(Text::new(Key::ForumPostTitleHint), false, window, cx);
        let message = ComposerEditor::area(Text::new(Key::ForumPostMessageHint), 6, 12, window, cx);
        let (models, actions) = (view.models.clone(), Rc::clone(&view.actions));
        let handle = window.window_handle();
        let tree = models.read(cx).shown_tree().clone();
        let dialog = cx.new(|cx| {
            let mut subscriptions = vec![
                title.subscribe(window, cx, |d: &mut Self, ev, window, cx| match ev {
                    FieldEvent::Submit => d.submit(window, cx),
                    FieldEvent::Changed => d.edited(Part::Title, cx),
                }),
                message.subscribe(window, cx, |d: &mut Self, ev, _, cx| {
                    if ev == ComposerEvent::Changed {
                        d.edited(Part::Message, cx);
                    }
                }),
                cx.observe(&tree, |_, _, cx| cx.notify()),
                cx.on_release(Self::released),
            ];
            if let Some(desk) = UploadDesk::get(cx) {
                subscriptions.push(cx.observe(&desk.board, |d, _, cx| d.edited(Part::Files, cx)));
            }
            Self {
                view: weak,
                models,
                actions,
                host: host.downgrade(),
                window: handle,
                session,
                forum,
                title,
                message,
                tags: Vec::new(),
                first_tag: cx.focus_handle().tab_stop(true),
                error: None,
                sending: false,
                request: 0,
                repeat: false,
                maybe_made: false,
                made: false,
                _subscriptions: subscriptions,
            }
        });
        present(host, &dialog, window, cx);
        // What was typed is worth more than a stray click.
        host.update(cx, |o, _| o.keep_on_scrim());
        dialog.update(cx, |d, cx| d.title.focus(window, cx));
        dialog
    }

    /// However the window went: files of a post that was not made leave the
    /// server.
    fn released(&mut self, cx: &mut App) {
        if self.sending {
            self.hold(false, cx);
        }
        if let Some(desk) = UploadDesk::get(cx) {
            desk.clear_notice(self.at(), cx);
        }
        if !self.made {
            let keep = self.sending || self.maybe_made;
            self.actions.end_post(self.session, self.forum, keep, &[]);
        }
    }

    /// Why the post did not go.
    pub fn error(&self) -> Option<&Text> {
        self.error.as_ref().map(|(_, text)| text)
    }

    fn hold(&self, held: bool, cx: &mut App) {
        self.host.update(cx, |o, _| o.hold(held)).ok();
    }

    pub(crate) fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    fn at(&self) -> DraftKey {
        DraftKey {
            session: self.session,
            channel: self.forum,
        }
    }

    /// The forum, also while another server is on screen.
    fn channel(&self, cx: &App) -> Option<Arc<ChannelRow>> {
        let m = self.models.read(cx);
        m.channel(self.session, self.forum).cloned()
    }

    /// Whether its forum or its session is gone.
    pub(crate) fn is_orphan(&self, cx: &App) -> bool {
        self.channel(cx).is_none()
    }

    /// Whether closing the window would lose something: what was written, a
    /// file, or the answer to a post on its way.
    pub(crate) fn is_in_use(&self, cx: &App) -> bool {
        self.sending
            || !self.title.value(cx).trim().is_empty()
            || !self.message.value(cx).trim().is_empty()
            || !self.files(cx).is_empty()
    }

    fn edited(&mut self, part: Part, cx: &mut Context<Self>) {
        self.error.take_if(|(of, _)| *of == part);
        cx.notify();
    }

    fn toggle(&mut self, tag: TagId, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if let Some(i) = self.tags.iter().position(|t| *t == tag) {
            self.tags.remove(i);
        } else {
            self.tags.push(tag);
        }
        self.edited(Part::Tags, cx);
    }

    /// The tags picked that the forum still has, in its order.
    fn picked(&self, cx: &App) -> Vec<TagId> {
        let board = self.channel(cx).and_then(|c| c.forum.clone());
        board.map_or_else(Vec::new, |b| {
            let ids = b.tags.iter().map(|t| t.id);
            ids.filter(|id| self.tags.contains(id)).collect()
        })
    }

    /// The post as written, or what is missing.
    fn written(&self, cx: &App) -> Result<NewPost, (Part, Text)> {
        let err = |part, key| Err((part, Text::new(key)));
        let title = self.title.value(cx).trim().to_owned();
        if title.is_empty() {
            return err(Part::Title, Key::ForumPostNoTitle);
        }
        if title.chars().count() > MAX_THREAD_NAME_CHARS {
            let max = MAX_THREAD_NAME_CHARS.to_string();
            let text = Text::new(Key::ForumPostTitleTooLong).arg("max", max);
            return Err((Part::Title, text));
        }
        if !thread_name_is_valid(&title) {
            return err(Part::Title, Key::ForumPostRejected);
        }
        let tags = self.picked(cx);
        let board = self.channel(cx).and_then(|c| c.forum.clone());
        if tags.is_empty() && board.is_some_and(|b| b.require_tag && !b.tags.is_empty()) {
            return err(Part::Tags, Key::ForumPostNoTag);
        }
        let files = (self.actions).post_files(self.session, self.forum, self.repeat);
        let files = match files {
            PostFiles::Ready(files) => files,
            PostFiles::Uploading => return err(Part::Files, Key::ForumPostWaitForFiles),
            PostFiles::Failed => return err(Part::Files, Key::ForumPostFailedFile),
        };
        if let Some(key) = self.attach_refused(cx).filter(|_| !files.is_empty()) {
            return err(Part::Files, key);
        }
        let content = self.message.value(cx).trim().to_owned();
        if content.chars().count() > MAX_MESSAGE_CHARS {
            let max = MAX_MESSAGE_CHARS.to_string();
            let text = Text::new(Key::ForumPostTooLong).arg("max", max);
            return Err((Part::Message, text));
        }
        if content.is_empty() && files.is_empty() {
            return err(Part::Message, Key::ForumPostNoMessage);
        }
        Ok(NewPost {
            channel: self.forum,
            title,
            content,
            files,
            tags,
        })
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let post = match self.written(cx) {
            Ok(post) => post,
            Err(e) => {
                match e.0 {
                    Part::Title => self.title.focus(window, cx),
                    Part::Message => self.message.focus(window, cx),
                    Part::Tags => window.focus(&self.first_tag, cx),
                    Part::Files | Part::Post => {}
                }
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        self.error = None;
        self.request += 1;
        let number = self.request;
        let Some(mut answers) = self.actions.create_post(self.session, post) else {
            self.failed(Text::new(Key::ForumPostOffline), cx);
            return;
        };
        self.sending = true;
        self.hold(true, cx);
        self.message.set_locked(true, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut answered = false;
            loop {
                // The session may end without an answer.
                let outcome = match answers.recv().await {
                    Some(outcome) => outcome,
                    None if answered => return,
                    None => PostOutcome::Unconfirmed,
                };
                answered = true;
                let there = this.update_in(cx, |d, window, cx| {
                    d.answered(number, outcome, window, cx);
                });
                if there.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The answer to request `number`. After "no answer" the post may still
    /// turn out to be there, whichever request made it.
    fn answered(
        &mut self,
        number: u64,
        outcome: PostOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.made {
            return;
        }
        let error = match outcome {
            PostOutcome::Created { post, skipped } => {
                self.finish(post, &skipped, cx);
                return;
            }
            _ if number != self.request => return,
            PostOutcome::Refused { code, .. } => why(code),
            PostOutcome::Unconfirmed => {
                self.maybe_made = true;
                Key::ForumPostUnconfirmed
            }
            PostOutcome::NotSent => Key::ForumPostOffline,
        };
        self.repeat = error == Key::ForumPostUnconfirmed;
        self.message.set_locked(false, window, cx);
        self.failed(Text::new(error), cx);
    }

    fn failed(&mut self, text: Text, cx: &mut Context<Self>) {
        self.sending = false;
        self.hold(false, cx);
        self.error = Some((Part::Post, text));
        cx.notify();
    }

    fn finish(&mut self, post: Option<ChannelId>, skipped: &[String], cx: &mut Context<Self>) {
        self.made = true;
        self.sending = false;
        self.hold(false, cx);
        (self.actions).end_post(self.session, self.forum, true, skipped);
        let left_out = match skipped.len() {
            0 => None,
            1 => Some(Text::new(Key::ForumPostSkippedOne)),
            n => Some(Text::new(Key::ForumPostSkipped).arg("count", n.to_string())),
        };
        if let Some(text) = left_out {
            Toast::new(ToastKind::Warning, text).show(cx);
        }
        self.close(cx);
        let place = Some((self.session, self.forum));
        (self.view)
            .update(cx, |v, cx| {
                if let Some(post) = post.filter(|_| v.place == place) {
                    v.open_post(post, cx);
                }
            })
            .ok();
    }
}
