//! Files on a message (UI-23): the "+", the tray, refusals,
//! dragged and pasted files, drafts per conversation, and the row of a
//! message that waits for its files.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::task::{Poll, Waker};

use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, FileDropEvent, OfferedImage, Point};
use owncord_client::OutboxError;
use owncord_client::images::BoxFuture;
use owncord_client::types::{
    Attachment, ClientMessageId, DeltaGroup, DeltaKind, FailReason, MessageKey, MessageRow, Rev,
    RowState, ServerPolicies, UploadError, UploadPolicy,
};
use owncord_client::uploads::{
    AddRefusal, MAX_ATTACHMENTS, Running, SendRefusal, UploadData, UploadFailure, UploadFile,
    UploadId, UploadItem, UploadState,
};
use owncord_services::UploadActions;
use owncord_viewmodel::DraftKey;

use super::*;

/// How long another program takes to hand a picture over.
const HANDOVER: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct State {
    changes: u64,
    waiting: Vec<Waker>,
    next: u64,
    files: Vec<(DraftKey, Option<ClientMessageId>, UploadItem)>,
    /// Messages sent with files: where, the text, how many files.
    sent: Vec<(DraftKey, String, usize)>,
    /// The outbox does not take the next message.
    pub(super) reject: bool,
    /// The client has too much waiting to ask it.
    pub(super) busy: bool,
    /// What the views asked for messages on their way.
    asked: Vec<&'static str>,
    /// Voice messages sent: where, how long, the message replied to.
    pub(super) voices: Vec<(ChannelId, u32, Option<MessageId>)>,
}

/// Uploads that go as far as the test says.
#[derive(Clone, Default)]
pub(super) struct Fake(pub(super) Arc<Mutex<State>>);

impl Fake {
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.0.lock().unwrap();
        let out = f(&mut s);
        s.changes += 1;
        for w in s.waiting.drain(..) {
            w.wake();
        }
        out
    }

    fn set(&self, vcx: &mut VisualTestContext, ix: usize, state: UploadState) {
        self.with(|s| s.files[ix].2.state = state);
        vcx.run_until_parked();
    }

    fn all(&self, vcx: &mut VisualTestContext, state: UploadState) {
        self.with(|s| {
            for f in &mut s.files {
                f.2.state = state.clone();
            }
        });
        vcx.run_until_parked();
    }

    pub(super) fn names(&self, channel: i64) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .files
            .iter()
            .filter(|(at, sent, _)| at.channel == ch(channel) && sent.is_none())
            .map(|f| f.2.name.clone())
            .collect()
    }

    pub(super) fn sent(&self) -> Vec<(ChannelId, String, usize)> {
        let s = self.0.lock().unwrap();
        s.sent
            .iter()
            .map(|(at, text, n)| (at.channel, text.clone(), *n))
            .collect()
    }
}

fn blocked(name: &str, policy: &UploadPolicy) -> Option<UploadState> {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let hit = policy.blocked_extensions.iter().any(|b| b == ext);
    hit.then(|| {
        UploadState::Failed(UploadFailure::BlockedType {
            extension: ext.to_owned(),
        })
    })
}

impl UploadActions for Fake {
    fn next_change(&self, seen: u64) -> BoxFuture<'static, Option<u64>> {
        let state = Arc::clone(&self.0);
        Box::pin(std::future::poll_fn(move |cx| {
            let mut s = state.lock().unwrap();
            if s.changes == seen {
                s.waiting.push(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(Some(s.changes))
        }))
    }
    fn add(
        &self,
        at: DraftKey,
        file: UploadFile,
        policy: &UploadPolicy,
        can_attach: Option<bool>,
    ) -> Result<UploadId, AddRefusal> {
        if policy.max_upload_bytes == 0 {
            return Err(AddRefusal::Disabled);
        }
        if can_attach == Some(false) {
            return Err(AddRefusal::NotAllowed);
        }
        self.with(|s| {
            let taken = s.files.iter().filter(|f| f.0 == at && f.1.is_none());
            if taken.count() >= MAX_ATTACHMENTS {
                return Err(AddRefusal::TooMany);
            }
            s.next += 1;
            let id = UploadId::fake(s.next);
            let state = blocked(&file.name, policy).unwrap_or(UploadState::Done);
            let item = UploadItem {
                id,
                name: file.name,
                data: file.data,
                state,
            };
            s.files.push((at, None, item));
            Ok(id)
        })
    }
    fn draft(&self, at: DraftKey) -> Vec<UploadItem> {
        let s = self.0.lock().unwrap();
        s.files
            .iter()
            .filter(|f| f.0 == at && f.1.is_none())
            .map(|f| f.2.clone())
            .collect()
    }
    fn remove(&self, session: SessionId, id: UploadId) {
        fixtures::here(session);
        self.with(|s| s.files.retain(|f| f.2.id != id));
    }
    fn retry(&self, session: SessionId, id: UploadId) {
        fixtures::here(session);
        self.with(|s| {
            for f in s.files.iter_mut().filter(|f| f.2.id == id) {
                f.2.state = UploadState::Waiting;
            }
        });
    }
    fn toggle_spoiler(&self, session: SessionId, id: UploadId) {
        fixtures::here(session);
        self.with(|s| {
            for f in s.files.iter_mut().filter(|f| f.2.id == id) {
                f.2.name = match f.2.name.strip_prefix("SPOILER_") {
                    Some(plain) => plain.to_owned(),
                    None => format!("SPOILER_{}", f.2.name),
                };
            }
        });
    }
    fn apply_policy(&self, session: SessionId, policy: &UploadPolicy) {
        fixtures::here(session);
        self.with(|s| {
            for f in &mut s.files {
                if let Some(state) = blocked(&f.2.name, policy) {
                    f.2.state = state;
                }
            }
        });
    }
    fn running(&self) -> Running {
        let mut running = Running::default();
        for f in &self.0.lock().unwrap().files {
            if matches!(f.2.state, UploadState::Uploading { .. }) {
                running.drafts |= f.1.is_none();
                running.messages |= f.1.is_some();
            }
        }
        running
    }
    fn send(
        &self,
        at: DraftKey,
        text: String,
        _: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, Result<(), OutboxError>>, SendRefusal> {
        let files = self.draft(at);
        if files.is_empty() {
            return Err(SendRefusal::NoFiles);
        }
        if files
            .iter()
            .any(|f| matches!(f.state, UploadState::Failed(_)))
        {
            return Err(SendRefusal::FailedFile);
        }
        if self.with(|s| s.busy) {
            return Err(SendRefusal::Busy);
        }
        let taken = self.with(|s| {
            if s.reject {
                return Err(OutboxError::Full);
            }
            s.sent.push((at, text, files.len()));
            for f in s.files.iter_mut().filter(|f| f.0 == at) {
                f.1 = Some(message());
            }
            Ok(())
        });
        Ok(Box::pin(std::future::ready(taken)))
    }
    fn send_file(
        &self,
        at: DraftKey,
        file: UploadFile,
        _: &UploadPolicy,
        reply: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, bool>, SendRefusal> {
        let UploadData::Voice(_, note) = &file.data else {
            return Err(SendRefusal::NoFiles);
        };
        self.with(|s| {
            if s.reject {
                return Err(SendRefusal::Busy);
            }
            let reply = reply.map(|r| r.id);
            s.voices.push((at.channel, note.duration_ms, reply));
            Ok(Box::pin(std::future::ready(true)) as BoxFuture<'static, bool>)
        })
    }
    fn sending(&self, session: SessionId, id: ClientMessageId) -> Vec<UploadItem> {
        fixtures::here(session);
        let s = self.0.lock().unwrap();
        s.files
            .iter()
            .filter(|f| f.1 == Some(id))
            .map(|f| f.2.clone())
            .collect()
    }
    fn cancel_send(&self, session: SessionId, _: ClientMessageId) {
        fixtures::here(session);
        self.with(|s| s.asked.push("cancel"));
    }
    fn resend(&self, session: SessionId, _: ClientMessageId) {
        fixtures::here(session);
        self.with(|s| s.asked.push("retry"));
    }
    fn discard_send(&self, session: SessionId, _: ClientMessageId) {
        fixtures::here(session);
        self.with(|s| s.asked.push("discard"));
    }
}

fn message() -> ClientMessageId {
    ClientMessageId::new(1_800_000_000_000, [7; 16]).unwrap()
}

pub(super) struct Rig {
    pub(super) shell: Entity<ServerShell>,
    pub(super) models: Entity<ViewModels>,
    pub(super) up: Fake,
    pub(super) sent: Rc<Sent>,
    pub(super) vcx: VisualTestContext,
}

pub(super) fn start(cx: &mut TestAppContext) -> Rig {
    let up = Fake::default();
    let actions = Arc::new(up.clone());
    cx.update(|cx| owncord_services::init_uploads(actions, cx));
    let (shell, sent, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    Rig {
        shell,
        models,
        up,
        sent,
        vcx,
    }
}

impl Rig {
    fn apply(&mut self, rev: u64, kinds: Vec<DeltaKind>) {
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    /// The server's new upload policy.
    pub(super) fn policy(&mut self, rev: u64, change: impl FnOnce(&mut UploadPolicy)) {
        let mut policies = ServerPolicies::default();
        change(&mut policies.upload);
        let policies = Arc::new(policies);
        self.apply(rev, vec![DeltaKind::PoliciesChanged { policies }]);
    }

    /// Whether the viewer may attach files in the open channel.
    pub(super) fn permission(&mut self, rev: u64, can: bool) {
        let mut channels = fixtures::channels().to_vec();
        for c in &mut channels {
            if c.id == ch(fixtures::GENERAL) {
                Arc::make_mut(c).can_attach = Some(can);
            }
        }
        let channels = channels.into();
        self.apply(rev, vec![DeltaKind::ChannelTreeChanged { channels }]);
    }

    /// "Upload a file" in the "+" menu.
    fn press_upload(&mut self) {
        click(&mut self.vcx, "plus");
        self.vcx.simulate_keystrokes("down enter");
        self.vcx.run_until_parked();
    }

    pub(super) fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    pub(super) fn error(&mut self) -> Option<String> {
        self.vcx.run_until_parked();
        let text = self
            .vcx
            .read_entity(&self.shell, |s, cx| s.tray().read(cx).error_text(cx));
        assert_eq!(text.is_some(), self.drawn("upload-error"));
        text.map(|t| t.to_string())
    }

    fn drag(&mut self, event: FileDropEvent) {
        self.vcx.simulate_event(event);
        self.vcx.run_until_parked();
    }

    pub(super) fn drag_over(&mut self, at: Point<Pixels>, paths: &[&str]) {
        self.drag(FileDropEvent::Entered {
            position: at,
            paths: external(paths),
        });
        self.drag(FileDropEvent::Pending { position: at });
    }

    pub(super) fn drop_on(&mut self, name: &'static str, paths: &[&str]) {
        let at = bounds(&mut self.vcx, name).center();
        self.drag_over(at, paths);
        self.drag(FileDropEvent::Submit { position: at });
    }

    fn paste(&mut self, item: ClipboardItem) {
        self.vcx.update(|_, cx| cx.write_to_clipboard(item));
        self.vcx.simulate_keystrokes("ctrl-v");
        self.vcx.run_until_parked();
    }

    /// Another program copied a picture and hands it over after [`HANDOVER`].
    fn picture_copied_elsewhere(&mut self) {
        let png = owncord_client::images::encode_png(4, 4, &[255; 64]).unwrap();
        let there = self.vcx.executor().timer(HANDOVER);
        let image = self.vcx.executor().spawn(async move {
            there.await;
            Some(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))
        });
        let format = gpui::ImageFormat::Png;
        self.vcx.offer_image(OfferedImage { format, image });
    }

    /// Whether the bytes of the file `ix` are there, sent or not.
    fn is_here(&self, ix: usize) -> bool {
        self.up.with(|s| s.files[ix].2.data.is_here())
    }

    pub(super) fn text(&mut self) -> String {
        composer_text(&self.shell, &mut self.vcx)
    }

    /// The message with files as the last row, in `state`.
    fn row(&mut self, rev: u64, state: RowState, names: &[&str]) {
        let mut row: MessageRow = (*fixtures::messages(fixtures::GENERAL, 1)[0]).clone();
        row.key = MessageKey::Local(message());
        row.client_message_id = Some(message());
        row.state = state;
        row.attachments = names
            .iter()
            .map(|n| Attachment {
                id: String::new(),
                filename: (*n).to_owned(),
                size: 10,
                mime_type: None,
                url: None,
                width: None,
                height: None,
                duration_ms: None,
                waveform: None,
            })
            .collect();
        let window = WindowKey(ch(fixtures::GENERAL));
        let row = Arc::new(row);
        let kind = if rev == 2 {
            DeltaKind::MessagesAppended {
                window,
                rows: vec![row],
            }
        } else {
            DeltaKind::MessageReplaced { window, row }
        };
        self.apply(rev, vec![kind]);
    }
}

fn external(paths: &[&str]) -> ExternalPaths {
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    ExternalPaths(paths.into())
}

/// The picker takes several files; each gets a tile that can be marked as a
/// spoiler (pictures only) and removed, with a bar while it uploads.
#[gpui::test]
fn picked_files_become_tiles(cx: &mut TestAppContext) {
    let mut r = start(cx);
    assert!(!r.drawn("upload-tray"));
    r.press_upload();
    assert!(r.vcx.did_prompt_for_paths());
    r.vcx.simulate_path_prompt_response(|o| {
        assert!(o.files && o.multiple && !o.directories);
        Some(vec!["/tmp/desk.jpg".into(), "/tmp/notes.zip".into()])
    });
    r.vcx.run_until_parked();
    assert_eq!(r.up.names(1), ["desk.jpg", "notes.zip"]);
    let tile = bounds(&mut r.vcx, "upload-tile-0");
    assert_eq!((tile.size.width, tile.size.height), (px(96.), px(96.)));
    assert!(!r.drawn("upload-progress-0"), "it is uploaded");
    assert!(!r.drawn("upload-spoiler-1"), "only pictures");
    let tray = bounds(&mut r.vcx, "upload-tray");
    let plus = bounds(&mut r.vcx, "plus");
    assert!(tray.bottom() <= plus.top(), "the tray is above the box");

    click(&mut r.vcx, "upload-spoiler-0");
    assert_eq!(r.up.names(1)[0], "SPOILER_desk.jpg");
    let (sent, total) = (5, 10);
    r.up.set(&mut r.vcx, 1, UploadState::Uploading { sent, total });
    assert!(r.drawn("upload-progress-1"));

    click(&mut r.vcx, "upload-remove-0");
    assert_eq!(r.up.names(1), ["notes.zip"]);
    click(&mut r.vcx, "upload-remove-0");
    assert!(!r.drawn("upload-tray"));

    r.vcx.simulate_keystrokes("ctrl-shift-u");
    r.vcx
        .simulate_path_prompt_response(|_| Some(vec!["/tmp/key.zip".into()]));
    r.vcx.run_until_parked();
    assert_eq!(r.up.names(1), ["key.zip"], "the key asks too");
}

/// A picture on disk shows itself in its tile.
#[gpui::test]
#[expect(clippy::disallowed_methods, reason = "the test's own file")]
fn a_picture_shows_its_thumbnail(cx: &mut TestAppContext) {
    let mut r = start(cx);
    let png = owncord_client::images::encode_png(4, 4, &[255; 64]).unwrap();
    let path = std::env::temp_dir().join(format!("oc-tray-{}.png", std::process::id()));
    std::fs::write(&path, png).unwrap();
    r.drop_on("composer", &[path.to_str().unwrap(), "/nowhere/gone.png"]);
    assert!(drawn_soon(&mut r.vcx, "upload-thumb-0"));
    std::fs::remove_file(&path).unwrap();
    assert!(!r.drawn("upload-thumb-1"), "a file that is not there");
    assert!(r.drawn("upload-tile-1"));
}

/// Every refusal has its sentence; Remove takes the file out, the x only the
/// sentence, and Retry starts a failed upload again.
#[gpui::test]
fn the_error_bar_says_why_a_file_is_refused(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.drop_on("composer", &["/tmp/backup.zip", "/tmp/a.png"]);
    assert_eq!(r.error(), None);
    let max = 50 * 1024 * 1024;
    r.up.set(
        &mut r.vcx,
        0,
        UploadState::Failed(UploadFailure::TooLarge { max }),
    );
    let too_large = "backup.zip is too large. The limit on this server is 50 MB.";
    assert_eq!(r.error().as_deref(), Some(too_large));
    assert!(!r.drawn("upload-retry-0"), "trying again cannot help");
    click(&mut r.vcx, "upload-error-dismiss");
    assert_eq!(r.error(), None);
    assert_eq!(r.up.names(1).len(), 2, "its tile stays");
    r.vcx.simulate_keystrokes("enter");
    assert!(r.up.sent().is_empty(), "a refused file holds the message");
    assert_eq!(r.error().as_deref(), Some(too_large));
    click(&mut r.vcx, "upload-error-remove");
    assert_eq!(r.up.names(1), ["a.png"]);
    assert_eq!(r.error(), None);

    r.up.set(
        &mut r.vcx,
        0,
        UploadState::Failed(UploadFailure::Upload(UploadError::Network)),
    );
    assert_eq!(
        r.error().as_deref(),
        Some("Couldn't upload the file. No connection to the server. Try again.")
    );
    click(&mut r.vcx, "upload-retry-0");
    assert_eq!(r.error(), None);
    assert!(r.drawn("upload-progress-0"));

    r.policy(2, |p| p.blocked_extensions = vec!["exe".into()]);
    r.drop_on("composer", &["/tmp/run.exe"]);
    assert_eq!(
        r.error().as_deref(),
        Some("run.exe can't be uploaded: this server doesn't allow .exe files.")
    );
    click(&mut r.vcx, "upload-error-remove");

    let many: Vec<String> = (0..12).map(|n| format!("/tmp/{n}.txt")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    r.drop_on("composer", &many);
    assert_eq!(r.up.names(1).len(), MAX_ATTACHMENTS, "as many as fit");
    let too_many = "You can attach at most 10 files to a message.";
    assert_eq!(r.error().as_deref(), Some(too_many));
    r.vcx.simulate_input("x");
    assert_eq!(r.error(), None, "typing acts on it");
}

/// Files dragged over the chat show the zone; leaving hides it, a drop adds
/// tiles, and the rest of the window takes nothing.
#[gpui::test]
fn files_dragged_over_the_chat_show_the_zone_and_drop(cx: &mut TestAppContext) {
    let mut r = start(cx);
    let chat = bounds(&mut r.vcx, "main-pane").center();
    let sidebar = bounds(&mut r.vcx, "sidebar").center();
    r.drag_over(chat, &["/tmp/a.png"]);
    let zone = bounds(&mut r.vcx, "drop-zone");
    assert!(zone.contains(&chat) && !zone.contains(&sidebar));
    r.drag(FileDropEvent::Pending { position: sidebar });
    assert!(!r.drawn("drop-zone"));
    r.drag(FileDropEvent::Submit { position: sidebar });
    assert!(r.up.names(1).is_empty());

    r.drag_over(chat, &["/tmp/a.png"]);
    r.drag(FileDropEvent::Exited);
    assert!(!r.drawn("drop-zone"), "the drag left the window");

    r.drag_over(chat, &["/tmp/a.png", "/tmp/b.zip"]);
    r.drag(FileDropEvent::Submit { position: chat });
    assert!(!r.drawn("drop-zone"));
    assert_eq!(r.up.names(1), ["a.png", "b.zip"]);
}

/// A copied picture belongs to the message as soon as it is pasted: Enter
/// right after it sends both. A Windows screen capture comes as a bitmap.
#[gpui::test]
fn a_picture_pasted_just_before_enter_goes_along(cx: &mut TestAppContext) {
    // One pixel, 24 bits deep: the two headers, the pixel and its padding.
    let mut bmp =
        b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
    bmp.resize(58, 0);
    let pictures = [
        (gpui::ImageFormat::Png, vec![1, 2, 3]),
        (gpui::ImageFormat::Bmp, bmp),
    ];
    for (format, bytes) in pictures {
        let mut r = start(cx);
        r.vcx.simulate_input("look");
        let picture = gpui::Image::from_bytes(format, bytes);
        let item = ClipboardItem::new_image(&picture);
        r.vcx.update(|_, cx| cx.write_to_clipboard(item));
        // Both keys come before anything in the background runs.
        r.vcx.simulate_keystrokes("ctrl-v enter");
        assert_eq!(r.up.sent(), [(ch(1), "look".to_owned(), 1)], "{format:?}");
        assert_eq!(r.up.names(1), [""; 0]);
    }
}

/// Copied files and a copied picture become tiles; text still pastes, also
/// when it comes with a picture of itself or names a file that is not here.
#[gpui::test]
fn files_and_pictures_paste_as_tiles_and_text_as_text(cx: &mut TestAppContext) {
    let mut r = start(cx);
    let entries = vec![ClipboardEntry::ExternalPaths(external(&["/tmp/a.pdf"]))];
    r.paste(ClipboardItem { entries });
    assert_eq!(r.up.names(1), ["a.pdf"]);

    let picture = || gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3]);
    r.paste(ClipboardItem::new_image(&picture()));
    assert_eq!(r.up.names(1), ["a.pdf", "image.png"]);
    assert_eq!(r.text(), "");

    r.paste(ClipboardItem::new_string("你好 ".into()));
    let mut both = ClipboardItem::new_string("A1".into());
    both.entries.push(ClipboardEntry::Image(picture()));
    r.paste(both);
    r.paste(ClipboardItem::new_string(" file:///nowhere/x.png".into()));
    assert_eq!(r.text(), "你好 A1 file:///nowhere/x.png");
    assert_eq!(r.up.names(1).len(), 2);

    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    r.paste(ClipboardItem::new_string(format!(
        "file://{}\n",
        here.to_str().unwrap()
    )));
    assert_eq!(r.up.names(1).len(), 2, "text is never taken as a file");
    assert!(r.text().contains("Cargo.toml"));
}

/// A picture another program still hands over has its place in the draft at
/// once: Enter before it is here sends it with that message.
#[gpui::test]
fn enter_right_after_a_paste_takes_the_picture_along(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.picture_copied_elsewhere();
    r.vcx.simulate_keystrokes("ctrl-v");
    r.vcx.simulate_input("look");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert_eq!(r.up.sent(), [(ch(1), "look".to_owned(), 1)]);
    assert!(!r.is_here(0) && r.up.names(1).is_empty());
    r.vcx.executor().advance_clock(HANDOVER);
    r.vcx.run_until_parked();
    assert!(r.is_here(0));
    assert_eq!(r.up.sent().len(), 1);
    assert!(r.up.names(1).is_empty(), "nothing for the next message");
}

/// It stays with the channel it was pasted in, and shows itself once it is
/// here. A text goes before a picture that is offered with it.
#[gpui::test]
fn a_picture_that_comes_later_keeps_to_its_channel(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.picture_copied_elsewhere();
    r.vcx.simulate_keystrokes("ctrl-v");
    assert!(r.drawn("upload-tile-0"));
    r.vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&r.shell, &mut r.vcx), Some(ch(2)));
    r.vcx.executor().advance_clock(HANDOVER);
    r.vcx.run_until_parked();
    assert_eq!(r.up.names(1), ["image.png"]);
    assert!(r.up.names(2).is_empty() && !r.drawn("upload-tray"));
    r.vcx.simulate_keystrokes("alt-up");
    assert!(drawn_soon(&mut r.vcx, "upload-thumb-0"));

    r.picture_copied_elsewhere();
    r.paste(ClipboardItem::new_string("cells".into()));
    assert_eq!((r.text().as_str(), r.up.names(1).len()), ("cells", 1));
    r.paste(ClipboardItem::new_string(" ".into()));
    assert_eq!((r.text().as_str(), r.up.names(1).len()), ("cells", 2));
}

/// A text too long to send goes into message.txt with one press, and waits
/// there beside what is typed next. A paste that would be too long becomes
/// that file at once; one that fits, also over a selection, stays text.
#[gpui::test]
fn a_long_text_goes_as_a_file(cx: &mut TestAppContext) {
    let mut r = start(cx);
    let long = "ä".repeat(3990);
    r.paste(ClipboardItem::new_string(long.clone()));
    assert_eq!(r.text(), long);
    r.paste(ClipboardItem::new_string("b".repeat(11)));
    assert_eq!(r.up.names(1), ["message.txt"], "4001 characters");
    assert_eq!(r.text(), long, "the text in the box stays");
    r.vcx.simulate_keystrokes("ctrl-a");
    r.paste(ClipboardItem::new_string("b".repeat(4000)));
    assert_eq!(r.up.names(1).len(), 1, "it takes the place of the rest");
    assert_eq!(r.text().len(), 4000);

    assert!(!r.drawn("composer-as-file"));
    r.vcx.simulate_input("bb");
    r.vcx.simulate_keystrokes("enter");
    assert!(r.up.sent().is_empty());
    click(&mut r.vcx, "composer-as-file");
    assert_eq!(r.up.names(1), ["message.txt", "message.txt"]);
    assert_eq!(r.text(), "");
    assert!(!r.drawn("composer-too-long"));
    r.vcx.simulate_input("my notes");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent(), [(ch(1), "my notes".to_owned(), 2)]);
}

/// Where the server takes no such file, a long text stays a text and the
/// line over the box only says that it is too long.
#[gpui::test]
fn a_long_text_stays_where_no_file_is_taken(cx: &mut TestAppContext) {
    let mut r = start(cx);
    let long = "a".repeat(4001);
    r.policy(2, |p| p.blocked_extensions = vec!["txt".to_owned()]);
    r.paste(ClipboardItem::new_string(long.clone()));
    assert_eq!(r.text(), long);
    r.vcx.simulate_keystrokes("enter");
    assert!(r.drawn("composer-too-long"));
    assert!(!r.drawn("composer-as-file"));
    // Too large for the server, then just not.
    r.policy(3, |p| p.max_upload_bytes = 3991);
    assert!(!r.drawn("composer-as-file"));
    r.policy(4, |p| p.max_upload_bytes = 4001);
    assert!(r.drawn("composer-as-file"));
    r.permission(5, false);
    assert!(!r.drawn("composer-as-file"));
    assert!(r.up.names(1).is_empty());
}

/// Many files take two rows, and then the tray scrolls: the messages keep
/// their room.
#[gpui::test]
fn many_files_leave_the_messages_their_room(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.drop_on("composer", &["/tmp/a.png"]);
    let tile = bounds(&mut r.vcx, "upload-tile-0").size.height;
    let names: Vec<_> = (1..10).map(|n| format!("/tmp/{n}.png")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    r.drop_on("composer", &names);
    assert_eq!(r.up.names(1).len(), 10);
    // Narrow, as the DM popup is.
    r.vcx.simulate_resize(size(px(420.), px(720.)));
    r.vcx.run_until_parked();
    let tray = bounds(&mut r.vcx, "upload-tray").size.height;
    assert!(tray > tile * 2. && tray < tile * 3., "{tray}");
}

/// A file that is added below the two rows comes into view; one that is
/// taken away moves nothing.
#[gpui::test]
fn an_added_file_is_in_view(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.vcx.simulate_resize(size(px(420.), px(720.)));
    let names: Vec<_> = (0..9).map(|n| format!("/tmp/{n}.png")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    r.drop_on("composer", &names);
    r.drop_on("composer", &["/tmp/last.png"]);
    let in_view = |r: &mut Rig, tile: &'static str| {
        let tray = bounds(&mut r.vcx, "upload-tray");
        let tile = bounds(&mut r.vcx, tile);
        tile.top() >= tray.top() && tile.bottom() <= tray.bottom()
    };
    assert!(in_view(&mut r, "upload-tile-9"));
    assert!(!in_view(&mut r, "upload-tile-0"));

    let at = bounds(&mut r.vcx, "upload-tray").center();
    small_windows::scroll_by(&mut r.vcx, at, point(px(0.), px(800.)));
    assert!(in_view(&mut r, "upload-tile-0"));
    click(&mut r.vcx, "upload-remove-0");
    assert_eq!(r.up.names(1).len(), 9);
    assert!(in_view(&mut r, "upload-tile-0"));
}

/// Enter sends the text with the files, also while they still upload and
/// also without text. What the outbox does not take comes back.
#[gpui::test]
fn enter_sends_text_and_files(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.drop_on("composer", &["/tmp/a.png", "/tmp/b.png"]);
    let (sent, total) = (1, 10);
    r.up.all(&mut r.vcx, UploadState::Uploading { sent, total });
    r.vcx.simulate_input("look");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert_eq!(r.up.sent(), [(ch(1), "look".to_owned(), 2)]);
    assert!(r.sent.sends.borrow().is_empty(), "one message, not two");
    assert_eq!(r.text(), "");
    assert!(!r.drawn("upload-tray"));

    r.drop_on("composer", &["/tmp/c.png"]);
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent()[1], (ch(1), String::new(), 1));

    r.drop_on("composer", &["/tmp/d.png"]);
    r.up.with(|s| s.reject = true);
    r.vcx.simulate_input("again");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert_eq!(r.text(), "again");
    assert!(r.drawn("upload-tile-0"));

    // Without files it is an ordinary message.
    click(&mut r.vcx, "upload-remove-0");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.sent.sends.borrow().last().unwrap().2, "again");
}

/// Edge case (a): files that arrive after the user left the channel land in
/// the one they were picked for, and each channel keeps its own.
#[gpui::test]
fn files_picked_before_a_switch_land_in_their_channel(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.press_upload();
    r.vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&r.shell, &mut r.vcx), Some(ch(2)));
    r.vcx
        .simulate_path_prompt_response(|_| Some(vec!["/tmp/late.png".into()]));
    r.vcx.run_until_parked();
    assert_eq!(r.up.names(1), ["late.png"]);
    assert!(r.up.names(2).is_empty() && !r.drawn("upload-tray"));

    r.drop_on("composer", &["/tmp/two.zip"]);
    assert_eq!(r.up.names(2), ["two.zip"]);
    // A drop on the way back goes to the channel that is open then.
    r.vcx.simulate_keystrokes("alt-up");
    assert!(r.drawn("upload-tile-0") && r.drawn("upload-spoiler-0"));
    r.drop_on("composer", &["/tmp/three.zip"]);
    assert_eq!(r.up.names(1), ["late.png", "three.zip"]);
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent(), [(ch(1), String::new(), 2)]);
    assert_eq!(r.up.names(2), ["two.zip"], "the other draft stays");
}

/// Edge case (b): the permission or the server's policy changes while the
/// tray has files. The bar says so and Enter sends nothing until the files
/// may go.
#[gpui::test]
fn a_change_of_policy_holds_the_files_back(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.drop_on("composer", &["/tmp/a.png", "/tmp/run.exe"]);
    r.vcx.simulate_input("hi");
    r.permission(2, false);
    let forbidden = "You can't attach files in this channel.";
    assert_eq!(r.error().as_deref(), Some(forbidden));
    assert!(!r.drawn("upload-error-dismiss"), "it stands");
    r.vcx.simulate_keystrokes("enter");
    assert!(r.up.sent().is_empty() && r.sent.sends.borrow().is_empty());
    assert_eq!(r.text(), "hi");
    click(&mut r.vcx, "plus");
    assert!(!r.vcx.did_prompt_for_paths(), "only stickers are left");
    r.vcx.simulate_keystrokes("escape");
    r.vcx.simulate_keystrokes("ctrl-shift-u");
    assert!(!r.vcx.did_prompt_for_paths(), "the key does nothing");
    let chat = bounds(&mut r.vcx, "main-pane").center();
    r.drag_over(chat, &["/tmp/b.png"]);
    assert!(!r.drawn("drop-zone"));
    r.drag(FileDropEvent::Submit { position: chat });
    assert_eq!(r.up.names(1).len(), 2);

    r.permission(3, true);
    r.policy(4, |p| p.max_upload_bytes = 0);
    let disabled = "Uploads are turned off on this server.";
    assert_eq!(r.error().as_deref(), Some(disabled));
    r.vcx.simulate_keystrokes("enter");
    assert!(r.up.sent().is_empty());

    r.policy(5, |p| p.blocked_extensions = vec!["exe".into()]);
    r.vcx.simulate_input("!");
    assert_eq!(
        r.error().as_deref(),
        Some("run.exe can't be uploaded: this server doesn't allow .exe files.")
    );
    r.vcx.simulate_keystrokes("enter");
    assert!(r.up.sent().is_empty());
    click(&mut r.vcx, "upload-error-remove");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent(), [(ch(1), "hi!".to_owned(), 1)]);
}

/// The row of a message that waits for its files shows them with Cancel
/// upload, then why it failed with Retry and Remove; a file the server
/// refuses offers no Retry.
#[gpui::test]
fn a_waiting_message_shows_its_files_and_cancels(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.drop_on("composer", &["/tmp/a.png", "/tmp/b.zip"]);
    let (sent, total) = (5, 10);
    r.up.all(&mut r.vcx, UploadState::Uploading { sent, total });
    r.vcx.simulate_keystrokes("enter");
    r.row(2, RowState::Pending, &["a.png", "b.zip"]);
    assert!(r.drawn("upload-chip-12-0") && r.drawn("upload-chip-12-1"));
    assert!(!r.drawn("file-card-12-0"), "nothing to download yet");
    let high = bounds(&mut r.vcx, "upload-strip-12").size.height;
    click(&mut r.vcx, "upload-cancel-12");

    r.up.all(&mut r.vcx, UploadState::Failed(UploadFailure::Cancelled));
    r.row(
        3,
        RowState::Failed(FailReason::UploadCancelled),
        &["a.png", "b.zip"],
    );
    assert!(r.drawn("send-failed-12") && !r.drawn("upload-cancel-12"));
    let failed = bounds(&mut r.vcx, "upload-strip-12").size.height;
    assert!(failed <= high, "the row does not grow");
    click(&mut r.vcx, "send-retry-12");
    click(&mut r.vcx, "send-delete-12");
    let asked = r.up.with(|s| s.asked.clone());
    assert_eq!(asked, ["cancel", "retry", "discard"]);

    r.up.set(
        &mut r.vcx,
        1,
        UploadState::Failed(UploadFailure::TooLarge { max: 1 }),
    );
    r.row(
        4,
        RowState::Failed(FailReason::UploadFailed),
        &["a.png", "b.zip"],
    );
    assert!(r.drawn("send-failed-12") && !r.drawn("send-retry-12"));
}

/// The DM popup and the thread panel have trays of their own. Files dropped
/// on the popup are the DM's, and stay while it is minimised.
#[gpui::test]
fn the_popup_and_the_thread_have_their_own_files(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(70, "jonas", 9, "hey")];
        fixtures::set_dms(&r.models, session(), dms, cx);
        let navigator = r.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_dm_popup(ch(70));
            cx.notify();
        });
    });
    r.vcx.run_until_parked();
    let popup = bounds(&mut r.vcx, "dm-popup").center();
    r.drag_over(popup, &["/tmp/dm.png"]);
    assert!(r.drawn("dm-drop-zone") && !r.drawn("drop-zone"));
    r.drag(FileDropEvent::Submit { position: popup });
    assert_eq!(r.up.names(70), ["dm.png"]);
    assert!(r.up.names(1).is_empty());
    click(&mut r.vcx, "dm-popup-minimise");
    assert!(!r.drawn("dm-upload-tray"));
    assert_eq!(r.up.names(70), ["dm.png"], "it goes on");
    click(&mut r.vcx, "dm-tab-0");
    assert!(r.drawn("dm-upload-tile-0"));
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent(), [(ch(70), String::new(), 1)]);
    click(&mut r.vcx, "dm-popup-close");

    thread_delta(&r.models, &mut r.vcx, 3, vec![map_vote(true)]);
    click(&mut r.vcx, "thread-chip-3");
    r.drop_on("thread-panel", &["/tmp/map.png"]);
    assert_eq!(r.up.names(50), ["map.png"]);
    assert!(r.drawn("thread-upload-tile-0") && !r.drawn("upload-tile-0"));
    r.vcx.simulate_input("vote");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent()[1], (ch(50), "vote".to_owned(), 1));
    // It follows its channel's permission.
    r.drop_on("thread-panel", &["/tmp/map2.png"]);
    r.permission(4, false);
    assert!(r.drawn("thread-upload-error"));
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.up.sent().len(), 2);
}
