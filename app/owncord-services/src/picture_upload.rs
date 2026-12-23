//! Changing a profile picture, a banner or a group icon (UI-82): the
//! system's file picker, the window that chooses the part that shows, and
//! the upload. Everyone's screens, this one included, follow the server's
//! own event about the change.
//!
//! A moving picture goes up as it is, without that window: cutting it would
//! stop it. Another place for a picture needs its rules in
//! `owncord_client::images::PictureRules` and its words here.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Entity, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    RenderImage, WeakEntity, Window,
};
use owncord_client::images::{BoxFuture, ChosenPicture, CutPicture, PictureProblem, PictureRules};
use owncord_client::types::{PicturePlace, SessionId, UploadError};
use owncord_ui::{CropFrame, CropView, Key, OverlayHost, Text, Theme, Toast, ToastKind, dialog};

/// Sends a picture to its place, or removes the one there with `None`:
/// `owncord_client`'s `Uploads::set_picture`, or a fake in tests.
pub type SendPicture = Rc<
    dyn Fn(
        SessionId,
        PicturePlace,
        Option<Arc<[u8]>>,
    ) -> BoxFuture<'static, Result<(), UploadError>>,
>;

struct Sender(SendPicture);

impl Global for Sender {}

/// Starts changing pictures; before this every change fails.
pub fn init_picture_upload(send: SendPicture, cx: &mut App) {
    cx.set_global(Sender(send));
}

/// Lets the user pick a picture for `place` and choose, in a window on
/// `host`, the part of it that shows; then sends it.
pub fn change_picture(
    host: &Entity<OverlayHost>,
    session: SessionId,
    place: PicturePlace,
    window: &Window,
    cx: &App,
) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let (host, window) = (host.downgrade(), window.window_handle());
    cx.spawn(async move |cx| match picked.await {
        Ok(Ok(Some(paths))) => {
            if let Some(path) = paths.first() {
                open(path, session, place, &host, window, cx).await;
            }
        }
        // No picker on this system (a desktop without a file portal).
        Ok(Err(_)) => cx.update(|cx| fail(Text::new(Key::AttachUnavailable), cx)),
        Ok(Ok(None)) | Err(_) => {}
    })
    .detach();
}

/// Takes the picture at `place` away.
pub fn remove_picture(session: SessionId, place: PicturePlace, cx: &App) {
    cx.spawn(async move |cx| {
        let sent = send(session, place, None, cx).await;
        cx.update(|cx| match sent {
            Ok(()) => done(place, false, cx),
            Err(e) => fail(refusal(e, place, Key::PictureRemoveFailed), cx),
        });
    })
    .detach();
}

async fn open(
    path: &Path,
    session: SessionId,
    place: PicturePlace,
    host: &WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) {
    let path = path.to_owned();
    let rules = PictureRules::of(place);
    let chosen = cx
        .background_executor()
        .spawn(async move { ChosenPicture::read(&path, rules) })
        .await;
    match chosen {
        Ok(ChosenPicture::Still(picture)) => {
            drop(window.update(cx, |_, window, cx| {
                if let Some(host) = host.upgrade() {
                    PictureDialog::open(&host, session, place, picture, window, cx);
                }
            }));
        }
        Ok(ChosenPicture::Moving(bytes)) => {
            let sent = send(session, place, Some(bytes), cx).await;
            cx.update(|cx| match sent {
                Ok(()) => done(place, true, cx),
                Err(e) => fail(refusal(e, place, Key::PictureFailed), cx),
            });
        }
        Err(e) => cx.update(|cx| fail(problem(e), cx)),
    }
}

async fn send(
    session: SessionId,
    place: PicturePlace,
    picture: Option<Arc<[u8]>>,
    cx: &AsyncApp,
) -> Result<(), UploadError> {
    let sent = cx.update(|cx| {
        cx.try_global::<Sender>()
            .map(|s| (s.0)(session, place, picture))
    });
    match sent {
        Some(sent) => sent.await,
        None => Err(UploadError::Network),
    }
}

fn done(place: PicturePlace, set: bool, cx: &mut App) {
    let key = match (place, set) {
        (PicturePlace::Avatar, true) => Key::AvatarUpdated,
        (PicturePlace::Avatar, false) => Key::AvatarRemoved,
        (PicturePlace::Banner, true) => Key::BannerUpdated,
        (PicturePlace::Banner, false) => Key::BannerRemoved,
        (PicturePlace::GroupIcon(_), true) => Key::GroupIconSet,
        (PicturePlace::GroupIcon(_), false) => Key::GroupIconGone,
    };
    Toast::new(ToastKind::Success, Text::new(key)).show(cx);
}

fn fail(why: Text, cx: &mut App) {
    Toast::new(ToastKind::Error, why).show(cx);
}

/// Why a chosen file is no picture for its place, as a sentence.
fn problem(why: PictureProblem) -> Text {
    match why {
        PictureProblem::Unreadable => Text::new(Key::PictureUnreadable),
        PictureProblem::NotAPicture => Text::new(Key::PictureNotImage),
        PictureProblem::TooLarge => Text::new(Key::PictureTooLarge),
        PictureProblem::MovingTooLarge { size, max_bytes } => Text::new(Key::PictureMovingTooLarge)
            .arg("width", size.width.to_string())
            .arg("height", size.height.to_string())
            .arg("mb", (max_bytes / (1024 * 1024)).to_string()),
    }
}

/// Why the server did not take a change; `other` for what has no words.
fn refusal(why: UploadError, place: PicturePlace, other: Key) -> Text {
    let own = matches!(place, PicturePlace::Avatar | PicturePlace::Banner);
    Text::new(match why {
        // These two routes are missing only where files are not stored.
        UploadError::Refused(404 | 405) if own => Key::PictureOff,
        UploadError::Refused(405) => Key::PictureOff,
        UploadError::RateLimited { .. } => Key::ProfileRateLimited,
        UploadError::QuotaFull => Key::UploadQuotaFull,
        UploadError::LowDisk => Key::UploadLowDisk,
        UploadError::Unauthorized => Key::UploadSessionExpired,
        UploadError::ShuttingDown => Key::UploadServerUnavailable,
        UploadError::Network => Key::UploadNoConnection,
        _ => other,
    })
}

/// The window that chooses the part that shows.
struct PictureDialog {
    host: WeakEntity<OverlayHost>,
    session: SessionId,
    place: PicturePlace,
    picture: CutPicture,
    crop: Entity<CropView>,
    busy: bool,
    problem: Option<Text>,
}

impl PictureDialog {
    fn open(
        host: &Entity<OverlayHost>,
        session: SessionId,
        place: PicturePlace,
        picture: CutPicture,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shown = &picture.shown;
        let size = (shown.width(), shown.height());
        let image = Arc::new(RenderImage::new(vec![shown.clone().into_frame()]));
        #[expect(clippy::cast_precision_loss, reason = "sides of a small picture")]
        let frame = match place {
            PicturePlace::Avatar | PicturePlace::GroupIcon(_) => CropFrame::Round,
            PicturePlace::Banner => {
                let size = PictureRules::of(place).size;
                CropFrame::Wide(size.width as f32 / size.height as f32)
            }
        };
        let crop = CropView::new(image, size, frame, window, cx);
        let view = cx.new(|_| Self {
            host: host.downgrade(),
            session,
            place,
            picture,
            crop: crop.clone(),
            busy: false,
            problem: None,
        });
        dialog::present(host, &view, window, cx);
        crop.update(cx, |c, cx| c.focus(window, cx));
    }

    fn use_it(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.problem = None;
        cx.notify();
        let (session, place) = (self.session, self.place);
        let (picture, part) = (self.picture.clone(), self.crop.read(cx).part());
        let (host, id) = (self.host.clone(), cx.entity_id());
        let window = window.window_handle();
        let file = cx
            .background_executor()
            .spawn(async move { picture.cut(part, PictureRules::of(place)) });
        cx.spawn(async move |this, cx| {
            let sent = match file.await {
                Ok(file) => send(session, place, Some(file), cx)
                    .await
                    .map_err(|e| refusal(e, place, Key::PictureFailed)),
                Err(e) => Err(problem(e)),
            };
            cx.update(|cx| match sent {
                Ok(()) => {
                    dialog::close_later(&host, id, window, cx);
                    done(place, true, cx);
                }
                // Closed meanwhile: there is no line left to say it on.
                Err(why) if this.upgrade().is_none() => fail(why, cx),
                Err(why) => drop(this.update(cx, |this, cx| {
                    this.busy = false;
                    this.problem = Some(why);
                    cx.notify();
                })),
            });
        })
        .detach();
    }
}

impl Render for PictureDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (host, id, this) = (self.host.clone(), cx.entity_id(), cx.entity().downgrade());
        dialog::frame(&t, Text::new(Key::PictureChoose))
            .debug_selector(|| "picture-dialog".into())
            .child(self.crop.clone())
            .children(
                self.problem
                    .clone()
                    .map(|p| dialog::error_line(&t, "picture-problem", p)),
            )
            .child(dialog::buttons(
                &t,
                "picture",
                Text::new(Key::PictureUse),
                true,
                self.busy,
                move |window, cx| dialog::close_later(&host, id, window.window_handle(), cx),
                move |window, cx| {
                    drop(this.update(cx, |this, cx| this.use_it(window, cx)));
                },
            ))
    }
}
