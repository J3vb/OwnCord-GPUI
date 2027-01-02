//! The camera screen that reads a QR code (UI-170, UI-171), as in the phone
//! app of the current client (J3vb/OwnCord
//! `Client/src/features/device-sign-in/scanDialog.ts`). It reads what the
//! camera sees now, never a picture from a file: a code somebody sent is not
//! on a computer in front of the user.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Bounds, Context, Corners, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, RenderImage,
    Styled as _, Subscription, Task, Window, black, canvas, div, px, relative, size,
};
use owncord_client::types::{CameraProblem, PictureSize, VideoState, VideoView, VideoViews};

use super::read::code_in;
use crate::held_picture::HeldPicture;
use crate::kit::{Button, IconName};
use crate::overlay::OverlayHost;
use crate::{Key, Text, Theme};

/// The size asked of the camera: enough for a code, whatever the screen.
const SIZE: PictureSize = PictureSize {
    width: 1280,
    height: 1280,
};

/// A picture is read this long after the one before it at the soonest.
const READ_EVERY: Duration = Duration::from_millis(150);

/// What the scanner says to who opened it.
#[derive(Clone, PartialEq, Eq)]
pub enum Scan {
    /// This text was read. Who listens closes the scanner, or says with
    /// [`Scanner::wrong`] what is the matter, and it goes on.
    Read(String),
    /// The user closed it.
    Closed,
}

impl std::fmt::Debug for Scan {
    // What a code says signs somebody in: it must not reach a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Read(_) => "Read",
            Self::Closed => "Closed",
        })
    }
}

/// The camera's picture over the whole window.
pub struct Scanner {
    view: Rc<VideoView>,
    picture: HeldPicture,
    state: VideoState,
    /// There was a picture, so the camera works.
    started: bool,
    /// What is wrong with the code last read.
    wrong: Option<Key>,
    /// Reads a picture, and the pause after it.
    reading: Option<Task<()>>,
    _pictures: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Scan> for Scanner {}

/// Opens the scanner on `host`. Only its own button and Escape close it.
pub fn open_scanner(
    views: &VideoViews,
    host: &Entity<OverlayHost>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Entity<Scanner> {
    let view = views.scan();
    let scanner = cx.new(|cx| Scanner::new(view, window, cx));
    let me = scanner.downgrade();
    host.update(cx, |host, cx| {
        let closed = move |_: &mut Window, cx: &mut gpui::App| {
            me.update(cx, |_, cx| cx.emit(Scan::Closed)).ok();
        };
        host.push(scanner.clone().into(), Some(Box::new(closed)), window, cx);
        host.keep_on_scrim();
    });
    scanner
}

impl Scanner {
    fn new(view: VideoView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = Rc::new(view);
        let source = Rc::clone(&view);
        let pictures = cx.spawn_in(window, async move |this, cx| {
            loop {
                source.changed().await;
                let gone = this.update_in(cx, |s, window, cx| s.refresh(window, cx));
                if gone.is_err() {
                    source.show(None);
                    return;
                }
            }
        });
        // On from here, and not only once it is drawn: starting takes a while.
        view.show(Some(SIZE));
        Self {
            state: view.state(),
            view,
            picture: HeldPicture::default(),
            started: false,
            wrong: None,
            reading: None,
            _pictures: pictures,
            _subscriptions: [
                cx.observe_window_visibility(window, |this, _, window, cx| {
                    if window.is_visible() {
                        cx.notify();
                    } else {
                        this.view.show(None);
                    }
                }),
                cx.on_release(|this, cx| this.picture.release(cx)),
            ],
        }
    }

    /// The code just read is not the one that was meant: says `why`, and
    /// goes on.
    pub fn wrong(&mut self, why: Key, cx: &mut Context<Self>) {
        if self.wrong.replace(why) != Some(why) {
            cx.notify();
        }
    }

    /// Takes the newest picture and state.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.picture.is_unseen(now) {
            self.view.show(None);
        }
        let state = self.view.state();
        let mut changed = std::mem::replace(&mut self.state, state) != state;
        if let Some(picture) = self.view.take()
            && self.picture.show(picture, now, window)
        {
            self.started = true;
            changed = true;
            self.read(cx);
        } else if state != VideoState::Showing {
            changed |= self.picture.clear(window);
        }
        if changed {
            cx.notify();
        }
    }

    /// Looks for a code in the picture, one at a time.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(image) = self
            .picture
            .image()
            .cloned()
            .filter(|_| self.reading.is_none())
        else {
            return;
        };
        self.reading = Some(cx.spawn(async move |this, cx| {
            let pause = cx.background_executor().timer(READ_EVERY);
            let found = cx
                .background_spawn(async move {
                    let (width, height) = pixels(&image)?;
                    code_in(image.as_bytes(0)?, width, height)
                })
                .await;
            if let Some(text) = found {
                this.update(cx, |_, cx| cx.emit(Scan::Read(text))).ok();
            }
            pause.await;
            this.update(cx, |this, _| this.reading = None).ok();
        }));
    }

    /// It is drawn: pictures are wanted.
    fn drawn(&self) {
        self.picture.drawn();
        self.view.show(Some(SIZE));
    }

    fn picture(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let me = cx.entity();
        let image = self.picture.image().cloned();
        canvas(
            move |_, window, cx| {
                if window.is_visible() {
                    me.read(cx).drawn();
                }
            },
            move |bounds, (), window, _| {
                if let Some(image) = image
                    && let Some(at) = pixels(&image).map(|shape| filling(bounds, shape))
                {
                    window
                        .paint_image(bounds, at, Corners::default(), image, 0, false)
                        .ok();
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    /// What the two lines under the picture say.
    fn lines(&self) -> (Option<Key>, Option<Key>) {
        let problem = match self.state {
            VideoState::NoCamera(CameraProblem::Denied) => Some(Key::ScanDenied),
            VideoState::NoCamera(_) => Some(Key::ScanFailed),
            _ => self.wrong,
        };
        let hint = match self.state {
            VideoState::NoCamera(_) => None,
            _ if self.started => Some(Key::ScanHint),
            _ => Some(Key::ScanStarting),
        };
        (problem, hint)
    }
}

impl Render for Scanner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (window_size, insets) = (window.viewport_size(), window.insets().effective());
        let width = window_size.width - insets.left - insets.right;
        let height = window_size.height - insets.top - insets.bottom;
        let me = cx.entity();
        let close = Button::icon(
            "qr-scan-close",
            IconName::Close,
            Text::new(Key::AccountSecurityClose),
        )
        .slim(44.)
        .high(44., cx)
        .on_click(move |_, cx| me.update(cx, |_, cx| cx.emit(Scan::Closed)));
        let (problem, hint) = self.lines();
        let picture = self.picture(cx);
        let t = Theme::of(cx);
        let c = t.colors;
        let line = |text: Key, color| {
            div()
                .my(px(8.))
                .text_color(color)
                .child(Text::new(text).resolve())
        };
        div()
            .debug_selector(|| "qr-scan".into())
            .flex()
            .flex_col()
            .w(width)
            .h(height)
            .bg(c.bg_primary)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .pt(px(20.))
                    .pb(px(16.))
                    .px(px(24.))
                    .child(
                        div()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(Text::new(Key::QrScanButton).resolve()),
                    )
                    .child(close),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .bg(black())
                    .child(picture)
                    .child(
                        div()
                            .relative()
                            .size((width * 0.7).min(window_size.height * 0.5))
                            .max_h(relative(1.))
                            .border(px(3.))
                            .border_color(c.accent)
                            .rounded(px(20.)),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "qr-scan-text".into())
                    .flex_none()
                    .pt(px(12.))
                    .px(px(24.))
                    .pb(px(20.))
                    .text_center()
                    .text_size(t.text.sm)
                    .line_height(relative(1.45))
                    .children(problem.map(|p| {
                        line(p, c.text_danger).debug_selector(|| "qr-scan-problem".into())
                    }))
                    .children(hint.map(|h| line(h, c.text_muted))),
            )
    }
}

fn pixels(image: &RenderImage) -> Option<(usize, usize)> {
    let size = image.size(0);
    let (width, height) = (size.width.0, size.height.0);
    Some((usize::try_from(width).ok()?, usize::try_from(height).ok()?))
}

/// Where a picture of this shape goes so that it fills `space`, whole in
/// one direction and cut off in the other.
#[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
fn filling(space: Bounds<Pixels>, (width, height): (usize, usize)) -> Bounds<Pixels> {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (space.size.width / px(width)).max(space.size.height / px(height));
    Bounds::centered_at(space.center(), size(px(width * scale), px(height * scale)))
}

#[cfg(any(test, feature = "test-support"))]
impl Scanner {
    /// The two lines under the picture (tests).
    pub fn says(&self) -> (Option<gpui::SharedString>, Option<gpui::SharedString>) {
        let (problem, hint) = self.lines();
        let text = |key| Text::new(key).resolve();
        (problem.map(text), hint.map(text))
    }
}

#[cfg(test)]
mod tests;
