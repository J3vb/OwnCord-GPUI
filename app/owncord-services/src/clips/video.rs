//! Videos in messages (D-703): the clip player plays them as clips, with
//! their pictures on a [`VideoScreen`]. A video that is not on screen for a
//! moment pauses. One that another clip took over from keeps its place.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, ObjectFit,
    ParentElement as _, Pixels, Render, RenderImage, Styled as _, StyledImage as _, Task, Window,
    canvas, div, img, px,
};
use owncord_bridge::spawn_tokio;
use owncord_client::clips::Playhead;
use owncord_client::types::{Attachment, SessionId};
use owncord_client::videos::{Showing, VideoError, load_showing};

use super::{ClipKey, ClipPlace, ClipPlayer, Clips, Current, Job, Played, Posters};

/// How long a video plays on while it is not on screen.
const UNSEEN: Duration = Duration::from_secs(1);

/// Of how many videos that another clip took over from the last picture is
/// kept. The others show their first one, and keep their place.
const LEFT_PICTURES: usize = 8;

/// The most pixels asked for per point: more is not seen.
const MOST_SCALE: f32 = 2.;

/// The pictures of a video, filling their parent.
pub struct VideoScreen {
    showing: Option<Arc<Showing>>,
    image: Option<Arc<RenderImage>>,
    corners: Pixels,
    drawn: Rc<Drawn>,
    _pictures: Task<()>,
}

/// What drawing a [`VideoScreen`] tells it.
struct Drawn {
    /// The size it is drawn at, in pixels.
    size: Cell<(u32, u32)>,
    /// The picture was drawn; the next one may take its place.
    done: Cell<bool>,
    /// A picture came before the last one was drawn.
    more: Cell<bool>,
    /// It was on screen since this was last asked.
    seen: Cell<bool>,
    window: Cell<Option<AnyWindowHandle>>,
}

impl VideoScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            showing: None,
            image: None,
            corners: px(0.),
            drawn: Rc::new(Drawn {
                size: Cell::new(super::posters::FIT),
                done: Cell::new(true),
                more: Cell::new(false),
                seen: Cell::new(true),
                window: Cell::new(None),
            }),
            _pictures: Task::ready(()),
        }
    }

    /// Whether it has a picture to show.
    pub fn has_picture(&self) -> bool {
        self.image.is_some()
    }

    /// The radius of its corners.
    pub fn set_corners(&mut self, corners: Pixels) {
        self.corners = corners;
    }

    /// Shows the pictures of `showing` as they come.
    fn show(&mut self, showing: Arc<Showing>, cx: &mut Context<Self>) {
        showing.set_fit(self.drawn.size.get());
        self.showing = Some(showing);
        self._pictures = cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, cx| {
                    this.take(cx);
                    this.showing.as_ref().map(|s| s.changed())
                });
                let Ok(Some(next)) = next else {
                    return;
                };
                next.await;
            }
        });
    }

    /// Takes the newest picture, once the last one was drawn.
    fn take(&mut self, cx: &mut Context<Self>) {
        if !self.drawn.done.get() {
            self.drawn.more.set(true);
            return;
        }
        let picture = self.showing.as_ref().and_then(|s| s.take_picture());
        let Some(frame) = picture.and_then(owncord_client::videos::Picture::into_frame) else {
            return;
        };
        self.drawn.done.set(false);
        let image = Arc::new(RenderImage::new(vec![frame]));
        if let Some(old) = self.image.replace(image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    /// Lets go of its last picture.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
        }
        // None is there to be drawn first.
        self.drawn.done.set(true);
        self.drawn.more.set(false);
        cx.notify();
    }

    /// Lets go of the video; its last picture stays.
    fn rest(&mut self) {
        self.showing = None;
        self._pictures = Task::ready(());
    }
}

impl Render for VideoScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (drawn, me) = (Rc::clone(&self.drawn), cx.weak_entity());
        let showing = self.showing.as_ref().map(Arc::downgrade);
        let noticed = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                drawn.window.set(Some(window.window_handle()));
                drawn.done.set(true);
                if drawn.more.replace(false) {
                    cx.defer(move |cx| {
                        me.update(cx, Self::take).ok();
                    });
                }
                let part = window.content_mask().bounds.intersect(&bounds).size;
                if part.width <= px(0.) || part.height <= px(0.) {
                    return;
                }
                drawn.seen.set(true);
                let scale = window.scale_factor().min(MOST_SCALE);
                let size = (
                    pixels(bounds.size.width, scale),
                    pixels(bounds.size.height, scale),
                );
                drawn.size.set(size);
                if let Some(showing) = showing.and_then(|s| s.upgrade()) {
                    showing.set_fit(size);
                }
            },
        );
        let picture = self.image.clone().map(|image| {
            img(image)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(self.corners)
        });
        div()
            .relative()
            .size_full()
            .children(picture)
            .child(noticed.absolute().inset_0())
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a size on the screen: positive and small"
)]
fn pixels(length: Pixels, scale: f32) -> u32 {
    (f32::from(length).max(1.) * scale).ceil() as u32
}

/// The video of a clip.
pub(super) struct Film {
    attachment: Attachment,
    screen: Entity<VideoScreen>,
    /// It fills the window.
    pub(super) full: bool,
    /// It plays, and waits for its file.
    waits: bool,
    /// Where it was at the last look.
    at: Duration,
    /// How long it has not been on screen.
    unseen: Duration,
}

impl Film {
    fn new(attachment: Attachment, screen: Entity<VideoScreen>, full: bool) -> Self {
        Self {
            attachment,
            screen,
            full,
            waits: false,
            at: Duration::MAX,
            unseen: Duration::ZERO,
        }
    }

    /// Lets go of what is in memory but the last picture.
    pub(super) fn rest(&mut self, cx: &mut App) {
        self.waits = false;
        self.screen.update(cx, |s, _| s.rest());
    }

    /// Looks at how the video that `head` steers plays, `passed` after the
    /// last look, and pauses one that is not on screen. In a window that
    /// cannot be seen it plays on, as sound does.
    pub(super) fn look(&mut self, head: &Playhead, passed: Duration, cx: &mut App) {
        let at = head.position();
        self.waits = head.is_playing() && std::mem::replace(&mut self.at, at) == at;
        let drawn = Rc::clone(&self.screen.read(cx).drawn);
        if !head.is_playing() || drawn.seen.replace(false) {
            self.unseen = Duration::ZERO;
            return;
        }
        let window = drawn.window.get();
        let hidden = window.and_then(|w| w.update(cx, |_, w, _| !w.is_visible()).ok());
        if hidden == Some(true) {
            return;
        }
        self.unseen += passed;
        if self.unseen >= UNSEEN {
            head.pause();
        }
    }
}

/// The pictures of a video that plays, or that played.
#[derive(Clone)]
pub struct VideoView {
    /// The pictures.
    pub screen: Entity<VideoScreen>,
    /// They fill the window, not their card.
    pub full: bool,
    /// It waits for more of its file.
    pub waits: bool,
}

impl Clips {
    /// The pictures of video `id` of `session`, once it was played.
    pub fn video(session: SessionId, id: &str, cx: &App) -> Option<VideoView> {
        let player = Self::player(cx)?;
        let film = player.read(cx).found(&(session, Arc::from(id)))?;
        film.film.as_ref().map(|film| VideoView {
            screen: film.screen.clone(),
            full: film.full,
            waits: film.waits,
        })
    }

    /// The video that fills the window.
    pub fn full_screen(cx: &App) -> Option<(SessionId, Attachment)> {
        let player = Self::player(cx)?;
        let current = player.read(cx).current.as_ref()?;
        let film = current.film.as_ref().filter(|f| f.full)?;
        Some((current.key.0, film.attachment.clone()))
    }

    /// Lets the video `attachment` fill the window; one that is not loaded
    /// starts to play there.
    pub fn fill_screen(
        session: SessionId,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let key = (session, Arc::from(attachment.id.as_str()));
        let current = Self::player(cx).is_some_and(|p| p.read(cx).is_current_clip(&key));
        if !current {
            Self::toggle(session, attachment, place, cx);
        }
        Self::set_full_screen(true, cx);
    }

    /// Ends that: the video is in its card again.
    pub fn leave_full_screen(cx: &mut App) {
        Self::set_full_screen(false, cx);
    }

    fn set_full_screen(on: bool, cx: &mut App) {
        if let Some(player) = Self::player(cx) {
            player.update(cx, |p, cx| {
                let film = p.current.as_mut().and_then(|c| c.film.as_mut());
                if let Some(film) = film.filter(|f| f.full != on) {
                    film.full = on;
                    cx.notify();
                }
            });
        }
    }

    /// Loads the video `attachment` and plays it, from where it was.
    pub(super) fn load_video(
        c: &Self,
        key: ClipKey,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let Some(fetch) = Posters::fetcher(cx) else {
            return;
        };
        c.player.update(cx, |p, cx| {
            let before = p.found(&key);
            let place = place.or_else(|| before.and_then(|c| c.place));
            let film = before.and_then(|c| c.film.as_ref());
            let full = film.is_some_and(|f| f.full);
            let screen = film.map(|f| f.screen.clone());
            let screen = screen.unwrap_or_else(|| cx.new(VideoScreen::new));
            let fit = screen.read(cx).drawn.size.get();
            let work = spawn_tokio(cx, load_showing(fetch, key.0, attachment.id.clone(), fit));
            let film = Film::new(attachment.clone(), screen, full);
            let generation = p.begin(key, place, Job::Video(Task::ready(())), Some(film), cx);
            let out = Arc::clone(&c.out);
            let task = cx.spawn(async move |this, cx| {
                let loaded = work.await.unwrap_or(Err(VideoError::Stopped));
                this.update(cx, |p, cx| {
                    if p.is_current(generation) {
                        p.loaded(loaded, &*out, cx);
                    }
                })
                .ok();
            });
            p.keep(Job::Video(task));
        });
    }
}

impl ClipPlayer {
    /// Lets go of the pictures of the videos that were left first.
    pub(super) fn trim_left(&self, cx: &mut App) {
        let mut kept: Vec<_> = (self.left.values())
            .filter_map(|c| Some((c.generation, c.film.as_ref()?.screen.clone())))
            .filter(|(_, screen)| screen.read(cx).has_picture())
            .collect();
        kept.sort_unstable_by_key(|(generation, _)| *generation);
        let over = kept.len().saturating_sub(LEFT_PICTURES);
        for (_, screen) in kept.into_iter().take(over) {
            screen.update(cx, VideoScreen::clear);
        }
    }

    /// The current video is there, or is not coming.
    fn loaded(
        &mut self,
        loaded: Result<Showing, VideoError>,
        out: &dyn owncord_client::clips::AudioOut,
        cx: &mut Context<Self>,
    ) {
        let showing = match loaded {
            Ok(showing) => Arc::new(showing),
            Err(why) => {
                if let Some(Current { key, now, .. }) = self.current.take() {
                    if !matches!(why, VideoError::Fetch | VideoError::Stopped) {
                        Posters::cannot_play(&key, cx);
                    }
                    self.failed.insert(key, now.rest());
                }
                cx.notify();
                return;
            }
        };
        if let Some(film) = self.current.as_ref().and_then(|c| c.film.as_ref()) {
            let shown = Arc::clone(&showing);
            film.screen.update(cx, |s, cx| s.show(shown, cx));
        }
        let head = Arc::clone(showing.head());
        self.put(Played::Video(showing), head, out, cx);
    }
}
