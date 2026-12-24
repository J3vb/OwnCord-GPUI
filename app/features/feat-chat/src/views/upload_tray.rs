//! A message box with its files (UI-23, D-214): the "+" (UI-104), the tray
//! of tiles above the box, the error bar above that, and the zone for files
//! dragged over the conversation. The main pane, the DM popup and the
//! thread panel each have one. Behaviour and wording follow the current
//! client (J3vb/OwnCord,
//! `Client/src/features/messaging/composer/{inputAttachments,inputSend,inputComposer}.ts`).
//!
//! Whatever adds files takes the conversation it is for when the user acts,
//! so files that arrive after a switch (a slow file picker, a picture still
//! being converted) land where they were meant to.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, DispatchPhase, DragMoveEvent,
    ElementId, Entity, ExternalPaths, FocusHandle, Hitbox, HitboxBehavior, InteractiveElement as _,
    IntoElement, MouseUpEvent, ObjectFit, ParentElement as _, PathPromptOptions, Pixels, Point,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, WeakEntity, Window, canvas, div, img, px, relative,
};
use owncord_client::types::{MAX_MESSAGE_CHARS, PostingLock, ReplyTo, UploadPolicy};
use owncord_client::uploads::{
    LONG_TEXT_FILE, MAX_ATTACHMENTS, SendRefusal, UploadData, UploadFailure, UploadFile, UploadId,
    UploadItem, UploadState, are_files, is_spoiler_name, plain_name, takes_long_text,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ComposerEditor, ComposerEvent, Key, Text, Theme, UserText};
use owncord_viewmodel::files::{FileKind, kind_of_name};
use owncord_viewmodel::{DraftKey, ViewModels, now_unix_ms};

use super::chat_bar::{ChatBar, Place, note_place};
use super::composer_ring::ComposerRing;
use super::message_box::MessageBox;
use super::shell::ServerShell;
use super::voice_bar::VoiceBar;
use crate::{SendAnswer, SendRejected};
use owncord_services::GifDesk;
use owncord_services::attach::{
    Pasted, add_files, failure_text, megabytes, pasted, picture_file, too_many,
};
use owncord_services::uploads::{UploadBoard, UploadDesk, files_at};

/// A tile's side, and its picture's.
const TILE: f32 = 96.;
const PICTURE: f32 = 64.;

/// The room a button takes at an end of the message box, and the room
/// beside it.
const BUTTON: f32 = 28.;
const BUTTONS_MARGIN: f32 = 12.;
/// The room of the ring before the last one, kept free so the text never moves
/// when the ring comes.
const RING_ROOM: f32 = 32.;

/// Which message box it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Main,
    Dm,
    Thread,
}

impl Pane {
    /// The id of the message box.
    fn composer(self) -> &'static str {
        match self {
            Self::Main => "composer",
            Self::Dm => "dm-composer",
            Self::Thread => "thread-composer",
        }
    }

    /// What its controls' ids start with.
    pub(super) fn prefix(self) -> &'static str {
        match self {
            Self::Main => "",
            Self::Dm => "dm-",
            Self::Thread => "thread-",
        }
    }
}

/// Whether files may be attached in a conversation, and why not.
pub(crate) struct Gate {
    pub(crate) policy: UploadPolicy,
    can_attach: Option<bool>,
    pub(crate) refused: Option<Key>,
}

/// The gate of `at` now. A thread follows its channel; a DM has no
/// permission of its own.
pub(crate) fn gate(models: &Entity<ViewModels>, at: DraftKey, cx: &App) -> Gate {
    let m = models.read(cx);
    let policy = m.policies(at.session).upload.clone();
    let threads = m.threads.read(cx);
    let channel = threads
        .get(at.session, at.channel)
        .map_or(at.channel, |t| t.parent);
    let tree = m.shown_tree().read(cx);
    let can_attach = (tree.session() == Some(at.session))
        .then(|| tree.channel(channel).and_then(|c| c.can_attach))
        .flatten();
    let refused = if policy.max_upload_bytes == 0 {
        Some(Key::AttachServerDisabled)
    } else if can_attach == Some(false) {
        let lock = m.posting_lock(at.session, channel, now_unix_ms(), cx);
        let waits = matches!(lock, Some(PostingLock::NewMember { .. }));
        Some(if waits {
            Key::AttachNewMember
        } else {
            Key::AttachNotAllowed
        })
    } else {
        None
    };
    Gate {
        policy,
        can_attach,
        refused,
    }
}

/// What became of the files when a message was sent.
pub(crate) enum FileSend {
    /// There are none: send the text as an ordinary message.
    NoFiles,
    /// They cannot go out now; the tray says why. Keep the text.
    Kept,
    /// The client did not take the message. Keep the text.
    Refused(SendRejected),
    /// The text went with them. A message the outbox does not take after all
    /// leaves its files in the draft again.
    Sent(SendAnswer),
}

/// Percent done; `None` before the first byte could go.
pub(crate) fn percent(state: &UploadState) -> Option<u8> {
    match state {
        UploadState::Waiting => Some(0),
        UploadState::Uploading { sent, total } => {
            let pct = sent.saturating_mul(100).checked_div(*total).unwrap_or(0);
            Some(u8::try_from(pct.min(100)).unwrap_or(100))
        }
        UploadState::Done | UploadState::Failed(_) => None,
    }
}

/// A progress bar, as wide as its parent.
pub(crate) fn progress_bar(percent: u8, cx: &App) -> gpui::Div {
    let c = Theme::of(cx).colors;
    div()
        .w_full()
        .h(px(4.))
        .rounded_full()
        .overflow_hidden()
        .bg(c.bg_active)
        .child(
            div()
                .h_full()
                .w(relative(f32::from(percent) / 100.))
                .bg(c.accent),
        )
}

/// Takes `files` into the draft `at` as far as they fit.
fn take(models: &Entity<ViewModels>, at: DraftKey, files: Vec<UploadFile>, cx: &mut App) {
    let gate = gate(models, at, cx);
    add_files(at, files, &gate.policy, gate.can_attach, cx);
}

/// What the line above a draft's tray says, and the file it is about: what
/// the conversation refuses while it has files, else the last refusal, else
/// the first file that failed.
fn error(
    at: DraftKey,
    board: &UploadBoard,
    files: &[UploadItem],
    gate: &Gate,
) -> Option<(Text, Option<UploadId>)> {
    if let Some(why) = gate.refused.filter(|_| !files.is_empty()) {
        return Some((Text::new(why), None));
    }
    if let Some(text) = board.notice(at) {
        return Some((text.clone(), None));
    }
    files.iter().find_map(|f| match &f.state {
        UploadState::Failed(why) if !board.dismissed.contains(&f.id) => {
            Some((failure_text(&f.name, why, &gate.policy), Some(f.id)))
        }
        _ => None,
    })
}

/// A message box and its files.
pub struct UploadTray {
    models: Entity<ViewModels>,
    pub(super) composer: ComposerEditor,
    /// Whose text, reply and GIF the files go with. Never read while
    /// sending, which that view does.
    pub(super) message_box: WeakEntity<MessageBox>,
    /// Slow mode and the length limit (UI-52).
    ring: Entity<ComposerRing>,
    /// Where the popup opens.
    pub(super) shell: WeakEntity<ServerShell>,
    pane: Pane,
    /// The conversation shown.
    pub(super) at: Option<DraftKey>,
    /// Where the buttons at the box's end are.
    pub(super) buttons: Place,
    /// Whether there was anything to send when it was last drawn.
    pub(super) was_ready: bool,
    /// The box's own placeholder, or why it is locked; with files an open box
    /// says what Enter does.
    placeholder: Text,
    /// How many files there were.
    had_files: usize,
    /// Where the tiles are: what is added comes into view.
    tiles: ScrollHandle,
    /// The policy the files were last held against.
    policy: Option<UploadPolicy>,
    zone: Entity<DropZone>,
    /// Records voice messages (UI-102).
    voice: Entity<VoiceBar>,
    _subs: Vec<Subscription>,
}

impl UploadTray {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        message_box: &Entity<MessageBox>,
        shell: WeakEntity<ServerShell>,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (composer, ring) = {
            let b = message_box.read(cx);
            (b.composer.clone(), b.ring().clone())
        };
        let m = models.read(cx);
        let (servers, tree, threads) =
            (m.servers.clone(), m.shown_tree().clone(), m.threads.clone());
        let mut subs = vec![
            // A policy that changed moves the server list too.
            cx.observe(&servers, |this, _, cx| {
                this.hold_policy(cx);
                cx.notify();
            }),
            cx.observe(&tree, |_, _, cx| cx.notify()),
            cx.observe(&threads, |_, _, cx| cx.notify()),
            // An edit is the user acting on the refusal, so the line goes.
            composer.subscribe(window, cx, |this, ev, _, cx| {
                if ev != ComposerEvent::Changed {
                    return;
                }
                this.follow_ready(cx);
                if let (Some(at), Some(desk)) = (this.at, UploadDesk::get(cx)) {
                    desk.clear_notice(at, cx);
                }
            }),
            // A GIF was picked or taken out, or the message went.
            cx.observe(message_box, |this, _, cx| this.follow_ready(cx)),
            cx.observe_global::<ChatBar>(|_, cx| cx.notify()),
        ];
        if let Some(gifs) = GifDesk::get(cx) {
            subs.push(cx.observe(&gifs.saved, |_, _, cx| cx.notify()));
        }
        if let Some(desk) = UploadDesk::get(cx) {
            subs.push(cx.observe_in(&desk.board, window, |this, _, window, cx| {
                this.follow_files(window, cx);
                cx.notify();
            }));
        }
        let voice = {
            let (models, composer, ring) = (models.clone(), composer.clone(), ring.clone());
            let shell = shell.clone();
            cx.new(|cx| VoiceBar::new(models, composer, ring, shell, pane, cx))
        };
        subs.push(cx.observe(&voice, |_, _, cx| cx.notify()));
        let me = cx.entity().downgrade();
        let this = cx.entity();
        message_box.update(cx, |b, cx| b.hold_tray(&this, cx));
        Self {
            models,
            voice,
            composer,
            message_box: message_box.downgrade(),
            ring,
            shell,
            pane,
            at: None,
            buttons: Place::default(),
            was_ready: false,
            placeholder: Text::new(Key::ComposerPlaceholder).arg("channel", ""),
            had_files: 0,
            tiles: ScrollHandle::new(),
            policy: None,
            zone: cx.new(|_| DropZone {
                tray: me,
                pane,
                over: None,
                hitbox: Rc::default(),
            }),
            _subs: subs,
        }
    }

    /// The zone for dragged files: the last child of the pane it covers,
    /// which must be positioned.
    pub(crate) fn zone(&self) -> Entity<DropZone> {
        self.zone.clone()
    }

    /// Shows the files of conversation `at`.
    pub(crate) fn show(
        &mut self,
        at: Option<DraftKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at.map(|k| k.session) != at.map(|k| k.session) {
            self.policy = None;
        }
        if self.at != at {
            self.tiles = ScrollHandle::new();
        }
        self.at = at;
        self.voice.update(cx, |v, cx| v.show(at, cx));
        self.hold_policy(cx);
        self.follow_placeholder(window, cx);
        cx.notify();
    }

    /// Sets the box's placeholder for when it has no files, or the reason it
    /// is locked.
    pub(crate) fn set_placeholder(
        &mut self,
        text: Text,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = text;
        self.place(window, cx);
    }

    fn place(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = if self.had_files > 0 && !self.locked() {
            Text::new(Key::ComposerWithFiles)
        } else {
            self.placeholder.clone()
        };
        self.composer.set_placeholder(text, window, cx);
    }

    fn follow_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (now, had) = (self.files(cx).len(), self.had_files);
        self.had_files = now;
        if (now > 0) != (had > 0) {
            self.place(window, cx);
        }
    }

    /// The files changed: the last of what was added is in view.
    fn follow_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had = self.had_files;
        self.follow_placeholder(window, cx);
        if self.had_files > had {
            self.tiles.scroll_to_item(self.had_files - 1);
        }
    }

    /// Whether the viewer may not write here: nothing can be added then.
    pub(super) fn locked(&self) -> bool {
        self.composer.is_locked()
    }

    /// The files of the conversation shown.
    fn files(&self, cx: &App) -> Vec<UploadItem> {
        self.at
            .zip(UploadDesk::get(cx))
            .map(|(at, desk)| desk.actions.draft(at))
            .unwrap_or_default()
    }

    /// Whether files wait to go with the next message.
    pub(crate) fn has_files(&self, cx: &App) -> bool {
        !self.files(cx).is_empty()
    }

    /// Gives the keyboard to the message box, or to the voice message in its
    /// place.
    pub(super) fn focus_box(&self, window: &mut Window, cx: &mut App) {
        match self.voice.read(cx).keyboard() {
            Some(bar) => window.focus(&bar, cx),
            None => self.composer.focus(window, cx),
        }
    }

    /// Whether a voice message is in the place of the text.
    pub(super) fn is_recording(&self, cx: &App) -> bool {
        self.voice.read(cx).is_open()
    }

    /// What [`Self::focus_box`] gives the keyboard to.
    pub(super) fn box_handle(&self, cx: &App) -> FocusHandle {
        let bar = self.voice.read(cx).keyboard();
        bar.unwrap_or_else(|| self.composer.focus_handle(cx))
    }

    /// Drops the voice message being recorded; whether there was one.
    pub(super) fn discard_voice(&self, window: &mut Window, cx: &mut App) -> bool {
        self.voice.update(cx, |v, cx| v.discard(window, cx))
    }

    /// Holds the session's unsent files against a policy that changed.
    fn hold_policy(&mut self, cx: &mut Context<Self>) {
        let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) else {
            return;
        };
        let policy = &self.models.read(cx).policies(at.session).upload;
        if self.policy.as_ref() != Some(policy) {
            desk.actions.apply_policy(at.session, policy);
            self.policy = Some(policy.clone());
        }
    }

    /// Sends `text` with the files of the draft, if it has any. A file that
    /// failed, or files the conversation no longer takes, hold it back.
    pub(crate) fn send(
        &mut self,
        text: &str,
        reply: Option<ReplyTo>,
        cx: &mut Context<Self>,
    ) -> FileSend {
        let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) else {
            return FileSend::NoFiles;
        };
        let files = desk.actions.draft(at);
        if files.is_empty() {
            return FileSend::NoFiles;
        }
        if gate(&self.models, at, cx).refused.is_some() {
            return FileSend::Kept;
        }
        // "Send again to attach them": those go up again with this message.
        for f in &files {
            if f.state == UploadState::Failed(UploadFailure::NotAttached) {
                desk.actions.retry(at.session, f.id);
            }
        }
        let text = if text.trim().is_empty() { "" } else { text };
        match desk.actions.send(at, text.to_owned(), reply) {
            Ok(taken) => {
                desk.clear_notice(at, cx);
                let answer = async move { taken.await.map_err(SendRejected::from) };
                FileSend::Sent(cx.background_executor().spawn(answer))
            }
            Err(SendRefusal::NoFiles) => FileSend::NoFiles,
            Err(SendRefusal::FailedFile) => {
                desk.board.update(cx, |b, cx| {
                    for f in &files {
                        b.dismissed.remove(&f.id);
                    }
                    cx.notify();
                });
                FileSend::Kept
            }
            Err(SendRefusal::TooMany) => {
                desk.refuse(at, too_many(), cx);
                FileSend::Kept
            }
            Err(SendRefusal::NoSession) => FileSend::Refused(SendRejected::NoSession),
            Err(SendRefusal::Busy) => FileSend::Refused(SendRejected::Busy),
            Err(SendRefusal::TooLong) => FileSend::Refused(SendRejected::Refused),
        }
    }

    /// The shortcut of Upload: the file window, where files may be attached.
    pub(super) fn pick_with_key(&mut self, cx: &mut Context<Self>) {
        let refused = (self.at).is_none_or(|at| gate(&self.models, at, cx).refused.is_some());
        if !refused && !self.locked() && UploadDesk::get(cx).is_some() {
            self.pick(cx);
        }
    }

    /// Whether the keyboard is in its message box.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.composer.is_focused(window, cx)
    }

    /// Upload in the "+" menu: the system's file picker.
    pub(super) fn pick(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.at else {
            return;
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let models = self.models.clone();
        cx.spawn(async move |_, cx| match chosen.await {
            Ok(Ok(Some(paths))) => {
                cx.update(|cx| take(&models, at, files_at(paths), cx));
            }
            // No picker on this system (a desktop without a file portal).
            Ok(Err(_)) => cx.update(|cx| {
                if let Some(desk) = UploadDesk::get(cx) {
                    desk.refuse(at, Text::new(Key::AttachUnavailable), cx);
                }
            }),
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
    }

    fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.at.filter(|_| !self.locked()) {
            // Enter sends them.
            self.focus_box(window, cx);
            take(&self.models, at, files_at(paths.paths().to_vec()), cx);
        }
    }

    /// Takes the files or the picture of a paste; `false` leaves it to the
    /// message box.
    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let desk = UploadDesk::get(cx).is_some() && !self.locked();
        let Some(at) = self.at.filter(|_| desk) else {
            return false;
        };
        match pasted(item) {
            None => {
                let text = item.text().filter(|t| !t.trim().is_empty());
                return text.is_some_and(|t| self.paste_long_text(t, cx));
            }
            Some(Pasted::Files(paths)) => take(&self.models, at, files_at(paths), cx),
            Some(Pasted::Addresses(paths, text)) => {
                self.paste_addresses(at, paths, text, window, cx);
            }
            Some(Pasted::Picture(image)) => {
                take(&self.models, at, vec![picture_file(image)], cx);
            }
        }
        true
    }

    /// Whether a text of `bytes` may go up as a file here and now.
    pub(super) fn takes_long_text(&self, bytes: usize, cx: &App) -> bool {
        let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) else {
            return false;
        };
        let gate = gate(&self.models, at, cx);
        gate.refused.is_none()
            && !self.locked()
            && takes_long_text(bytes, &gate.policy)
            && desk.actions.draft(at).len() < MAX_ATTACHMENTS
    }

    /// Attaches `text` as a file; `false`, and nothing changes, where it
    /// would not be taken.
    pub(super) fn attach_text(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.at.filter(|_| self.takes_long_text(text.len(), cx)) else {
            return false;
        };
        let file = UploadFile {
            name: LONG_TEXT_FILE.to_owned(),
            data: UploadData::Bytes(Arc::from(text.into_bytes())),
        };
        take(&self.models, at, vec![file], cx);
        true
    }

    /// A paste that makes the message too long becomes a file instead of a
    /// text that can never go. Where no file is taken it stays text.
    fn paste_long_text(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let typed = self.composer.value(cx);
        let selected = self.composer.selected(cx);
        let left = [typed.get(..selected.start), typed.get(selected.end..)];
        let after: usize = left
            .into_iter()
            .flatten()
            .chain([text.as_str()])
            .map(|t| t.chars().count())
            .sum();
        after > MAX_MESSAGE_CHARS && self.attach_text(text, cx)
    }

    /// Attaches what `text` names if all of it are files here, else pastes
    /// the text.
    fn paste_addresses(
        &self,
        at: DraftKey,
        paths: Vec<PathBuf>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let checked = cx
            .background_executor()
            .spawn(async move { are_files(&paths).then_some(paths) });
        cx.spawn_in(window, async move |this, cx| {
            let files = checked.await;
            drop(this.update_in(cx, |t, window, cx| match files {
                Some(paths) => take(&t.models, at, files_at(paths), cx),
                None if t.at == Some(at) => t.composer.insert(&text, window, cx),
                None => {
                    let drafts = t.models.read(cx).drafts.clone();
                    drafts.update(cx, |d, _| {
                        let mut draft = d.take(at);
                        draft.text.push_str(&text);
                        d.set(at, draft);
                    });
                }
            }));
        })
        .detach();
    }

    /// The id of one of this box's controls.
    pub(super) fn name(&self, part: &str) -> String {
        format!("{}{part}", self.pane.prefix())
    }

    /// "#general", "@Jonas" or the thread's name.
    fn target(&self, at: DraftKey, cx: &App) -> SharedString {
        let m = self.models.read(cx);
        if let Some(title) = super::dm_data::dm_title(m, at.session, at.channel, cx) {
            return format!("@{title}").into();
        }
        if let Some(t) = m.threads.read(cx).get(at.session, at.channel) {
            return t.name.to_string().into();
        }
        let name = m
            .shown_tree()
            .read(cx)
            .channel(at.channel)
            .map(|c| c.name.clone());
        format!("#{}", name.unwrap_or_default()).into()
    }

    /// The line above the tray ([`error`]).
    fn error_bar(
        &self,
        at: DraftKey,
        desk: &UploadDesk,
        files: &[UploadItem],
        gate: &Gate,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (text, file) = error(at, desk.board.read(cx), files, gate)?;
        // What the conversation refuses stands as long as it does.
        let stands = gate.refused.is_some() && !files.is_empty();
        let t = *Theme::of(cx);
        let c = t.colors;
        let selector = |part: &str| {
            let name = self.name(part);
            move || name.clone()
        };
        let remove = file.map(|id| {
            let desk = desk.clone();
            owncord_ui::pressable(
                div().id(SharedString::from(self.name("upload-error-remove"))),
                cx,
            )
            .debug_selector(selector("upload-error-remove"))
            .flex_none()
            .text_color(c.text_link)
            .underline()
            .cursor_pointer()
            .on_click(move |_, _, _| desk.actions.remove(at.session, id))
            .child(Text::new(Key::AttachRemoveFile).resolve())
        });
        let dismiss = (!stands).then(|| {
            let desk = desk.clone();
            let id = SharedString::from(self.name("upload-error-dismiss"));
            div()
                .debug_selector(selector("upload-error-dismiss"))
                .flex_none()
                .child(
                    Button::icon(id, IconName::X, Text::new(Key::AttachDismiss))
                        .small()
                        .on_click(move |_, cx| match file {
                            Some(file) => desk.board.update(cx, |b, cx| {
                                b.dismissed.insert(file);
                                cx.notify();
                            }),
                            None => desk.clear_notice(at, cx),
                        }),
                )
        });
        Some(
            div()
                .debug_selector(selector("upload-error"))
                .w_full()
                .mb(px(6.))
                .px(t.space.s3)
                .py(t.space.s1)
                .min_h(px(36.))
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.danger_fill)
                .bg(c.danger_fill.opacity(0.2))
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(
                    icon(IconName::CircleAlert)
                        .size(px(16.))
                        .text_color(c.text_danger),
                )
                .child(div().flex_1().min_w_0().child(text.resolve()))
                .children(remove)
                .children(dismiss)
                .into_any_element(),
        )
    }

    fn tray(
        &self,
        at: DraftKey,
        desk: &UploadDesk,
        files: &[UploadItem],
        gate: &Gate,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if files.is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let name = self.name("upload-tray");
        let mut out = div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name.clone())
            .w_full()
            // Two rows of tiles, and then it scrolls.
            .max_h(px(2. * TILE) + t.space.s3 + t.space.s3 + t.space.s2)
            .overflow_y_scroll()
            .px(t.space.s3)
            .pt(t.space.s3)
            .pb(t.space.s2)
            .flex()
            .flex_wrap()
            .gap(t.space.s3)
            .rounded_t(t.radius.md)
            .border_1()
            .border_b_0()
            .border_color(c.border)
            .bg(c.bg_tertiary);
        for (ix, file) in files.iter().enumerate() {
            out = out.child(self.tile(at, desk, ix, file, gate, cx));
        }
        Some(out.with_bar_of(&self.tiles, Bar::List).into_any_element())
    }

    fn tile(
        &self,
        at: DraftKey,
        desk: &UploadDesk,
        ix: usize,
        file: &UploadItem,
        gate: &Gate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let thumb = desk.board.update(cx, |b, cx| b.thumb(at, file, cx));
        let name = SharedString::from(plain_name(&file.name).to_owned());
        let kind = kind_of_name(&name);
        let spoiler = is_spoiler_name(&file.name);
        let failure = match &file.state {
            UploadState::Failed(why) => Some(why),
            _ => None,
        };
        let part = |part: &str| self.name(&format!("upload-{part}-{ix}"));
        let id = |p: &str| ElementId::Name(part(p).into());
        let selector = |p: &str| {
            let name = part(p);
            move || name.clone()
        };
        let picture = div()
            .relative()
            .size(px(PICTURE))
            .rounded(t.radius.sm)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match thumb {
                Some(image) => {
                    let selector = selector("thumb");
                    d.child(
                        div()
                            .debug_selector(selector)
                            .size_full()
                            .when(spoiler, |d| d.opacity(0.3))
                            .child(img(image).size_full().object_fit(ObjectFit::Cover)),
                    )
                }
                None => d.child(
                    icon(owncord_ui::file_icon(kind))
                        .size(px(28.))
                        .text_color(c.text_link),
                ),
            })
            .children(percent(&file.state).map(|pct| {
                div()
                    .debug_selector(selector("progress"))
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .child(progress_bar(pct, cx))
            }))
            .children(
                failure
                    .filter(|why| why.can_retry() && gate.refused.is_none())
                    .map(|_| {
                        let (actions, file) = (Arc::clone(&desk.actions), file.id);
                        owncord_ui::pressable(div().id(id("retry")), cx)
                            .debug_selector(selector("retry"))
                            .absolute()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(c.bg_overlay)
                            .text_size(t.text.sm)
                            .text_color(c.on_fill)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(move |_, _, _| actions.retry(at.session, file))
                            .child(Text::new(Key::UploadRetry).resolve())
                    }),
            );
        let toggle = matches!(kind, FileKind::Image | FileKind::Video).then(|| {
            let (actions, file) = (Arc::clone(&desk.actions), file.id);
            let ring = if spoiler { c.on_accent } else { c.focus_ring };
            owncord_ui::pressable_on(div().id(id("spoiler")), ring)
                .debug_selector(selector("spoiler"))
                .absolute()
                .top(px(4.))
                .left(px(4.))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border_strong)
                .bg(if spoiler { c.accent } else { c.bg_tertiary })
                .text_color(if spoiler { c.on_accent } else { c.text_normal })
                .cursor_pointer()
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::AttachMarkSpoiler).resolve(),
                ))
                .on_click(move |_, _, _| actions.toggle_spoiler(at.session, file))
                .child(icon(IconName::EyeOff).size(px(14.)))
        });
        let remove = {
            let (actions, file) = (Arc::clone(&desk.actions), file.id);
            owncord_ui::pressable_on(div().id(id("remove")), c.on_fill)
                .debug_selector(selector("remove"))
                .absolute()
                .top(px(-8.))
                .right(px(-8.))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(c.danger_fill)
                .hover(move |s| s.bg(c.danger_fill_hover))
                .text_color(c.on_fill)
                .cursor_pointer()
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::AttachRemove)
                        .arg("filename", name.clone())
                        .resolve(),
                ))
                .on_click(move |_, _, _| actions.remove(at.session, file))
                .child(icon(IconName::X).size(px(12.)))
        };
        let hint = failure.map_or_else(
            || name.clone(),
            |why| failure_text(&file.name, why, &gate.policy).resolve(),
        );
        div()
            .id(id("tile"))
            .debug_selector(selector("tile"))
            .relative()
            .flex_none()
            .size(px(TILE))
            .pt(px(6.))
            .px(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .rounded(t.radius.sm)
            .bg(c.bg_primary)
            .tooltip(owncord_ui::kit::tooltip(hint))
            .child(owncord_ui::edge(
                if failure.is_some() {
                    c.danger_fill
                } else {
                    c.border_strong
                },
                t.radius.sm,
            ))
            .child(picture)
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_normal)
                    .child(UserText::new(name.clone()).0),
            )
            .children(toggle)
            .child(remove)
            .into_any_element()
    }

    /// The shown conversation's files, by name with whether each failed
    /// (tests).
    pub fn shown(&self, cx: &App) -> Vec<(String, bool)> {
        self.files(cx)
            .into_iter()
            .map(|f| (f.name, matches!(f.state, UploadState::Failed(_))))
            .collect()
    }

    /// The error bar's text (tests).
    pub fn error_text(&self, cx: &App) -> Option<SharedString> {
        let (at, desk) = self.at.zip(UploadDesk::get(cx))?;
        let gate = gate(&self.models, at, cx);
        let (text, _) = error(at, desk.board.read(cx), &desk.actions.draft(at), &gate)?;
        Some(text.resolve())
    }
}

impl Render for UploadTray {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = ElementId::from(self.pane.composer());
        let Some(at) = self.at else {
            return div().w_full().child(self.composer.render(id));
        };
        let desk = UploadDesk::get(cx);
        let gate = gate(&self.models, at, cx);
        let plus = self.plus_button(&gate, cx);
        // Where the viewer may not post, the reason is all the box says.
        let locked = self.locked();
        let ring = (!locked).then(|| {
            div()
                .h(px(28.))
                .mr(px(4.))
                .flex()
                .items_center()
                .child(self.ring.clone())
        });
        self.was_ready = self.ready(cx);
        // A recording is a file.
        let mic = (ChatBar::get(cx).voice && !locked && gate.refused.is_none())
            .then(|| VoiceBar::button(&self.voice, cx))
            .flatten();
        let buttons: Vec<_> = mic
            .into_iter()
            .chain(self.bar_buttons(at.session, cx))
            .collect();
        let end = match buttons.len() {
            0 => 0.,
            n => BUTTON * n as f32 + BUTTONS_MARGIN,
        } + if ring.is_some() { RING_ROOM } else { 0. };
        let start = if plus.is_some() { BUTTON } else { 0. };
        let room = (px(start), px(end));
        let me: WeakEntity<Self> = cx.entity().downgrade();
        let field = self
            .composer
            .render_with(id, room, move |item, window, cx| {
                me.update(cx, |t, cx| t.paste(item, window, cx))
                    .unwrap_or(false)
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(desk.map(|desk| {
                let files = desk.actions.draft(at);
                // A press on a control leaves the focus in the message box.
                div()
                    .w_full()
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .children(self.error_bar(at, &desk, &files, &gate, cx))
                    .children(self.tray(at, &desk, &files, &gate, cx))
            }))
            .child(if self.is_recording(cx) {
                self.voice.clone().into_any_element()
            } else {
                div()
                    .id(SharedString::from(self.name("message-field")))
                    .relative()
                    // A narrow box cuts the reason short.
                    .when(locked, |d| {
                        d.tooltip(owncord_ui::kit::tooltip(self.placeholder.resolve()))
                    })
                    .child(field)
                    .children(plus.map(|b| {
                        let at = div().absolute().left(px(4.)).bottom(px(5.));
                        at.h(px(BUTTON)).flex().items_center().child(b)
                    }))
                    .child(
                        div()
                            .absolute()
                            .right(px(4.))
                            .bottom(px(5.))
                            .flex()
                            .items_center()
                            .child(note_place(&self.buttons))
                            .children(ring)
                            .children(buttons),
                    )
                    .into_any_element()
            })
    }
}

/// The dashed zone over a conversation while files are dragged over it. Its
/// own view, so a drag redraws nothing else. It lies over the whole pane
/// and lets every press through; what covers the pane (a dialog, the DM
/// popup) covers the zone too.
pub(crate) struct DropZone {
    tray: WeakEntity<UploadTray>,
    pane: Pane,
    /// The files dragged over it now.
    over: Option<ExternalPaths>,
    /// Where it was last drawn.
    hitbox: Rc<RefCell<Option<Hitbox>>>,
}

impl DropZone {
    /// Whether the pointer at `position` is on the zone. `on_drop` and
    /// `Hitbox::is_hovered` say no after a key press until the mouse moves
    /// without files (G-459), so the position decides.
    fn hit(&self, position: Point<Pixels>, window: &Window) -> bool {
        (self.hitbox.borrow().as_ref()).is_some_and(|h| h.is_hovered_at(position, window))
    }

    fn drag_moved(
        &mut self,
        ev: &DragMoveEvent<ExternalPaths>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let over = self.hit(ev.event.position, window);
        if over != self.over.is_some() {
            self.over = over.then(|| ev.drag(cx).clone());
            cx.notify();
        }
    }

    fn dropped(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paths) = self.over.take() else {
            return;
        };
        cx.notify();
        if cx.has_active_drag() && self.hit(at, window) {
            drop(
                self.tray
                    .update(cx, |t, cx| t.drop_paths(&paths, window, cx)),
            );
        }
    }

    /// "Drop to upload to #general" and the limits, when files can be
    /// dropped now.
    fn label(&self, cx: &App) -> Option<(Text, Text)> {
        let tray = self.tray.upgrade()?;
        let tray = tray.read(cx);
        let at = tray.at?;
        let gate = gate(&tray.models, at, cx);
        (gate.refused.is_none() && !tray.locked()).then(|| {
            (
                Text::new(Key::DropToUpload).arg("target", tray.target(at, cx)),
                Text::new(Key::DropLimits)
                    .arg("max", MAX_ATTACHMENTS.to_string())
                    .arg("limit", megabytes(gate.policy.max_upload_bytes)),
            )
        })
    }
}

impl Render for DropZone {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zone = div().absolute().top_0().left_0().size_full();
        if UploadDesk::get(cx).is_none() {
            return zone;
        }
        // A drag that left the window, or ended, raises no move here; it
        // redraws the window.
        if !cx.has_active_drag() {
            self.over = None;
        }
        let label = self.over.as_ref().and_then(|_| self.label(cx));
        let t = *Theme::of(cx);
        let c = t.colors;
        let name = format!("{}drop-zone", self.pane.prefix());
        let hitbox = Rc::clone(&self.hitbox);
        let me = cx.entity().downgrade();
        zone.on_drag_move::<ExternalPaths>(cx.listener(|this, ev, window, cx| {
            this.drag_moved(ev, window, cx);
        }))
        .child(
            canvas(
                move |bounds, window, _| {
                    let hit = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                    *hitbox.borrow_mut() = Some(hit);
                },
                move |_, (), window, _| {
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            drop(me.update(cx, |z, cx| z.dropped(ev.position, window, cx)));
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .children(label.map(|(title, limits)| {
            div()
                .absolute()
                .size_full()
                .p(t.space.s4)
                .bg(c.bg_primary.opacity(0.92))
                .child(
                    div()
                        .debug_selector(move || name.clone())
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(t.space.s2)
                        .rounded(t.radius.lg)
                        .border_2()
                        .border_dashed()
                        .border_color(c.accent)
                        .child(
                            icon(IconName::Upload)
                                .size(px(32.))
                                .text_color(c.accent_text),
                        )
                        .child(
                            div()
                                .text_size(t.text.lg)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(c.header_primary)
                                .child(title.resolve()),
                        )
                        .child(
                            div()
                                .text_size(t.text.sm)
                                .text_color(c.text_muted)
                                .child(limits.resolve()),
                        ),
                )
        }))
    }
}
