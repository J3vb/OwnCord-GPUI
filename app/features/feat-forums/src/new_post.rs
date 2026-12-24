//! New Post (UI-93): the title, the tags, the opening message and its
//! files, in a window over the shell. A refusal shows in place and keeps
//! what was written. The files are the draft of the forum channel while the
//! window is open.
//!
//! What it asks for, the checks and the words are those of J3vb/OwnCord
//! (AGPL-3.0): `Client/src/features/forums/NewPostDialog.ts`.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    ChannelId, ChannelRow, ForumTag, MAX_MESSAGE_CHARS, MAX_POST_TAGS, MAX_THREAD_NAME_CHARS,
    NewPost, PostOutcome, SessionId, TagId, UploadPolicy, WsErrorCode, thread_name_is_valid,
};
use owncord_client::uploads::{
    PostFiles, UploadFile, UploadItem, UploadState, are_files, plain_name,
};
use owncord_services::attach::{Pasted, add_files, failure_text, pasted, picture_file};
use owncord_services::uploads::{UploadDesk, files_at};
use owncord_ui::dialog::{close_later, error_line, present};
use owncord_ui::errors::refusal;
use owncord_ui::forum_tag::tag_chip;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, ComposerEditor, ComposerEvent, FieldEvent, Key, OverlayHost, Text,
    TextField, Theme, Toast, ToastKind, UserText,
};
use owncord_viewmodel::{DraftKey, ViewModels};

use crate::ForumActions;
use crate::view::ForumView;

const WIDTH: f32 = 540.;
/// What the window leaves free above and below, with its own head and foot.
const AROUND: f32 = 200.;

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
                    Part::Tags | Part::Files | Part::Post => {}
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

    // Files

    fn policy(&self, cx: &App) -> UploadPolicy {
        self.models.read(cx).policies(self.session).upload.clone()
    }

    fn can_attach(&self, cx: &App) -> bool {
        UploadDesk::get(cx).is_some()
            && self.policy(cx).max_upload_bytes > 0
            && self.channel(cx).and_then(|c| c.can_attach) != Some(false)
    }

    fn files(&self, cx: &App) -> Vec<UploadItem> {
        UploadDesk::get(cx).map_or_else(Vec::new, |desk| desk.actions.draft(self.at()))
    }

    fn take(&self, files: Vec<UploadFile>, cx: &mut Context<Self>) {
        let can_attach = self.channel(cx).and_then(|c| c.can_attach);
        let policy = self.policy(cx);
        add_files(self.at(), files, &policy, can_attach, cx);
    }

    fn pick_files(&self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                // No picker on this system (a desktop without a file portal).
                Ok(Err(_)) => {
                    let text = Text::new(Key::AttachUnavailable);
                    return this.update(cx, |d, cx| {
                        d.error = Some((Part::Files, text));
                        cx.notify();
                    });
                }
                Ok(Ok(None)) | Err(_) => return Ok(()),
            };
            this.update(cx, |d, cx| d.take(files_at(paths), cx))
        })
        .detach();
    }

    /// Takes pasted files and pictures; `false` leaves the paste to the
    /// message.
    fn paste(&self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sending || !self.can_attach(cx) {
            return false;
        }
        match pasted(item) {
            None => return false,
            Some(Pasted::Files(paths)) => self.take(files_at(paths), cx),
            Some(Pasted::Addresses(paths, text)) => self.paste_addresses(paths, text, window, cx),
            Some(Pasted::Picture(image)) => {
                let file = (cx.background_executor()).spawn(async move { picture_file(image) });
                cx.spawn(async move |this, cx| {
                    let file = file.await;
                    this.update(cx, |d, cx| d.take(vec![file], cx))
                })
                .detach();
            }
        }
        true
    }

    fn paste_addresses(
        &self,
        paths: Vec<PathBuf>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here =
            (cx.background_executor()).spawn(async move { are_files(&paths).then_some(paths) });
        cx.spawn_in(window, async move |this, cx| {
            let here = here.await;
            this.update_in(cx, |d, window, cx| match here {
                Some(paths) => d.take(files_at(paths), cx),
                None => d.message.insert(&text, window, cx),
            })
        })
        .detach();
    }

    // Drawing

    fn guidelines(&self, cx: &App) -> Option<AnyElement> {
        let topic = self.channel(cx)?.topic.clone()?;
        let topic = topic.trim();
        if topic.is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        Some(
            div()
                .debug_selector(|| "new-post-guidelines".into())
                .px(t.space.s3)
                .py(t.space.s2)
                .rounded(t.radius.sm)
                .bg(t.colors.bg_tertiary)
                .text_size(t.text.sm)
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.colors.header_primary)
                        .child(Text::new(Key::ForumGuidelines).resolve()),
                )
                .child(UserText::new(topic.to_owned()).0)
                .into_any_element(),
        )
    }

    /// The name over a field, with a note on the right.
    fn head(name: Key, note: Text, over: bool, cx: &App) -> gpui::Div {
        let t = *Theme::of(cx);
        div()
            .mb(t.space.s1)
            .flex()
            .items_end()
            .justify_between()
            .text_size(t.text.sm)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(name).resolve()),
            )
            .child(
                div()
                    .text_color(if over {
                        t.colors.text_danger
                    } else {
                        t.colors.text_muted
                    })
                    .child(note.resolve()),
            )
    }

    fn counted(name: Key, count: usize, max: usize, cx: &App) -> gpui::Div {
        let note = Text::new(Key::ForumPostCount)
            .arg("count", count.to_string())
            .arg("max", max.to_string());
        Self::head(name, note, count > max, cx)
    }

    fn tag_part(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = (self.channel(cx)?.forum.clone()).filter(|b| !b.tags.is_empty())?;
        let t = *Theme::of(cx);
        let note = if board.require_tag {
            Text::new(Key::ForumPostTagsRequired)
        } else {
            Text::new(Key::ForumPostTagsOptional).arg("max", MAX_POST_TAGS.to_string())
        };
        let picked = self.picked(cx);
        let full = picked.len() >= MAX_POST_TAGS;
        let chips: Vec<AnyElement> = (board.tags.iter())
            .map(|tag: &ForumTag| {
                let (id, on) = (tag.id, picked.contains(&tag.id));
                let name = format!("new-post-tag-{}", id.get());
                let off = full && !on;
                tag_chip(&t, name, tag, on, off)
                    .when(!off, |d| {
                        d.on_click(cx.listener(move |d, _, _, cx| d.toggle(id, cx)))
                    })
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .child(Self::head(Key::ForumPostTags, note, false, cx))
                .child(div().flex().flex_wrap().gap(t.space.s2).children(chips))
                .into_any_element(),
        )
    }

    fn file_chip(&self, file: &UploadItem, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let failed = match &file.state {
            UploadState::Failed(why) => Some(why),
            _ => None,
        };
        let state = match &file.state {
            UploadState::Done => None,
            UploadState::Failed(_) => Some(Key::ForumPostUploadFailed),
            UploadState::Waiting | UploadState::Uploading { .. } => Some(Key::ForumPostUploading),
        };
        let name = UserText::new(plain_name(&file.name).to_owned()).0;
        let (session, id) = (self.session, file.id);
        let selector = format!("new-post-file-{}", file.name);
        let retry = failed.filter(|why| why.can_retry()).map(|_| {
            Button::new(
                SharedString::from(format!("{selector}-retry")),
                ButtonKind::Ghost,
                Text::new(Key::UploadRetry),
            )
            .tiny()
            .on_click(move |_, cx| {
                if let Some(desk) = UploadDesk::get(cx) {
                    desk.actions.retry(session, id);
                }
            })
        });
        let remove = Button::icon(
            SharedString::from(format!("{selector}-remove")),
            IconName::X,
            Text::new(Key::ForumPostRemoveFile).arg("name", name.clone()),
        )
        .tiny()
        .disabled(self.sending)
        .on_click(move |_, cx| {
            if let Some(desk) = UploadDesk::get(cx) {
                desk.actions.remove(session, id);
            }
        });
        let remove_name = format!("{selector}-remove");
        div()
            .debug_selector(move || selector)
            .max_w_full()
            .min_w_0()
            .h(px(28.))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s1)
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if failed.is_some() {
                c.text_danger
            } else {
                c.border
            })
            .text_size(t.text.sm)
            .child(
                icon(IconName::Paperclip)
                    .size(px(13.))
                    .text_color(c.text_muted),
            )
            .child(div().min_w_0().truncate().child(name))
            .children(state.map(|key| {
                div()
                    .flex_none()
                    .text_color(c.text_muted)
                    .child(Text::new(key).resolve())
            }))
            .children(retry)
            .child(div().debug_selector(move || remove_name).child(remove))
            .into_any_element()
    }

    /// The attach button, the files and why one did not go.
    fn file_part(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.files(cx);
        let can_attach = self.can_attach(cx);
        if files.is_empty() && !can_attach {
            return None;
        }
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let attach = can_attach.then(|| {
            div().debug_selector(|| "new-post-attach".into()).child(
                Button::new(
                    "new-post-attach",
                    ButtonKind::Secondary,
                    Text::new(Key::ForumPostAttach),
                )
                .leading_icon(IconName::Paperclip)
                .small()
                .disabled(self.sending)
                .on_click(move |_, cx| drop(me.update(cx, |d, cx| d.pick_files(cx)))),
            )
        });
        let notice = UploadDesk::get(cx).and_then(|d| d.board.read(cx).notice(self.at()).cloned());
        let policy = self.policy(cx);
        let failed = || {
            files.iter().find_map(|f| match &f.state {
                UploadState::Failed(why) => Some(failure_text(&f.name, why, &policy)),
                _ => None,
            })
        };
        let line = notice.or_else(failed);
        let chips: Vec<AnyElement> = files.iter().map(|f| self.file_chip(f, cx)).collect();
        Some(
            div()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.s2)
                        .children(attach)
                        .children(chips),
                )
                .children(line.map(|text| error_line(&t, "new-post-file-error", text)))
                .into_any_element(),
        )
    }

    fn foot(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let (cancel, post) = (cx.entity().downgrade(), cx.entity().downgrade());
        let submit = if self.sending {
            Key::ForumPostSending
        } else {
            Key::ForumPostSubmit
        };
        div()
            .flex_none()
            .px(t.space.s5)
            .py(t.space.s3)
            .border_t_1()
            .border_color(t.colors.border)
            .children((self.error.clone()).map(|(_, text)| {
                error_line(&t, "new-post-error", text)
                    .mt(px(0.))
                    .mb(t.space.s3)
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(|| "new-post-cancel".into()).child(
                            Button::new(
                                "new-post-cancel",
                                ButtonKind::Secondary,
                                Text::new(Key::Cancel),
                            )
                            .disabled(self.sending)
                            .on_click(move |_, cx| drop(cancel.update(cx, |d, cx| d.close(cx)))),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "new-post-submit".into()).child(
                            Button::new("new-post-submit", ButtonKind::Primary, Text::new(submit))
                                .disabled(self.sending)
                                .loading(self.sending)
                                .on_click(move |window, cx| {
                                    drop(post.update(cx, |d, cx| d.submit(window, cx)));
                                }),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for NewPostDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let count = |text: SharedString| text.trim().chars().count();
        let titled = count(self.title.value(cx));
        let written = count(self.message.value(cx));
        let me = cx.entity().downgrade();
        let room = window.viewport_size().height - px(AROUND);
        let body = div()
            .id("new-post-body")
            .max_h(room.max(px(160.)))
            .overflow_y_scroll()
            .p(t.space.s5)
            .flex()
            .flex_col()
            .gap(t.space.s4)
            .children(self.guidelines(cx))
            .child(
                div()
                    .debug_selector(|| "new-post-title".into())
                    .child(Self::counted(
                        Key::ForumPostTitle,
                        titled,
                        MAX_THREAD_NAME_CHARS,
                        cx,
                    ))
                    .child(self.title.render("new-post-title".into())),
            )
            .children(self.tag_part(cx))
            .child(
                div()
                    .debug_selector(|| "new-post-message".into())
                    .child(Self::counted(
                        Key::ForumPostMessage,
                        written,
                        MAX_MESSAGE_CHARS,
                        cx,
                    ))
                    .child(self.message.render_area_with(
                        "new-post-message".into(),
                        move |item, window, cx| {
                            me.update(cx, |d, cx| d.paste(item, window, cx))
                                .unwrap_or(false)
                        },
                    )),
            )
            .children(self.file_part(cx));
        div()
            .debug_selector(|| "new-post".into())
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(24.))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(t.colors.bg_primary)
            .border_1()
            .border_color(t.colors.border)
            .shadow_lg()
            .child(
                div()
                    .flex_none()
                    .px(t.space.s5)
                    .py(t.space.s4)
                    .border_b_1()
                    .border_color(t.colors.border)
                    .text_size(t.text.lg)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::ForumNewPost).resolve()),
            )
            .child(body)
            .child(self.foot(cx))
    }
}
