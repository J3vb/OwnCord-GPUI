//! The pictures of a call, between the engine and the screen (section 9.6).
//!
//! Pictures do not go through the output queue: that one is ordered and
//! lossless, and a picture nobody has drawn yet is worthless once the next
//! one is there. Each place on the screen that shows a participant's camera
//! or screen opens a [`VideoView`]: the engine receives a source only while
//! a view of it is open, in the size the largest one needs, and each view
//! holds the newest picture until it is taken.

mod info;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::Thread;

use owncord_proto::{SessionId, UserId};
use tokio::sync::Notify;

use self::info::Infos;
pub use self::info::{InfoWatch, StreamInfo, StreamLimit};
use crate::types::CameraProblem;

/// Which picture of a participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum VideoKind {
    /// Their camera.
    Camera,
    /// Their shared screen or window.
    Screen,
}

/// A participant's camera or screen in the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VideoSource {
    /// Whose picture.
    pub user: UserId,
    /// Which one.
    pub kind: VideoKind,
}

/// A size in pixels of the screen (not scaled ones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PictureSize {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
}

/// One picture, ready to draw.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its size: what fits in the view, never larger than what was sent.
    pub size: PictureSize,
    /// Its pixels, four bytes each (blue, green, red, alpha 255), top row
    /// first, rows without padding.
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What a view's source does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum VideoState {
    /// No picture yet, or no longer.
    Waiting,
    /// Pictures arrive.
    Showing,
    /// Their client sends it without the call's end-to-end encryption: it is
    /// never received or shown (E2E-5).
    Refused,
    /// The preview's camera cannot be used.
    NoCamera(CameraProblem),
}

#[derive(Debug)]
struct View {
    key: Key,
    /// The size to draw at; `None` while it is not visible.
    size: Option<PictureSize>,
    /// Left and right are swapped.
    mirrored: bool,
    picture: Option<Picture>,
    /// The number of the feed's frame it last got.
    seen: u64,
    /// It got a picture of the present feed.
    showing: bool,
    wake: Arc<Notify>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// Someone's video in the call of a session (user ids are per server).
    Call(SessionId, VideoSource),
    /// This computer's camera, in a call or not.
    Preview,
}

#[derive(Debug, Clone, Copy)]
struct Feed {
    id: u64,
    /// Frames up to this number are over: the source went off after them.
    over: u64,
    /// The newest frame that arrived.
    newest: Option<Arrived>,
}

/// A frame of a source, whether a view draws it or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrived {
    /// Its number, rising by one each frame while the source stays the same.
    pub number: u64,
    /// The size it was sent in, as it is looked at.
    pub size: PictureSize,
}

#[derive(Debug, Default)]
struct State {
    next: u64,
    views: HashMap<u64, View>,
    /// The feed that owns each source now.
    feeds: HashMap<Key, Feed>,
    refused: HashSet<Key>,
    /// Why the preview shows nothing.
    preview_problem: Option<CameraProblem>,
    /// The thread that makes pictures.
    painter: Option<Thread>,
    infos: Infos,
}

impl State {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn views_of(&mut self, key: Key) -> impl Iterator<Item = &mut View> {
        self.views.values_mut().filter(move |v| v.key == key)
    }

    /// Every view of `key` waits for the first picture of another feed.
    fn restart(&mut self, key: Key) {
        for view in self.views_of(key) {
            view.picture = None;
            view.seen = 0;
            view.showing = false;
            view.wake.notify_one();
        }
    }

    /// Whether frame `number` of feed `id` may still reach the views.
    fn current(&self, key: Key, id: u64, number: u64) -> bool {
        self.feeds
            .get(&key)
            .is_some_and(|f| f.id == id && number > f.over)
    }

    fn wake_painter(&self) {
        if let Some(thread) = &self.painter {
            thread.unpark();
        }
    }
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    /// What the views want may have changed.
    wanted: Notify,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The two ends of an engine's pictures: the screen's and the engine's.
pub fn video_channel() -> (VideoViews, VideoStage) {
    let shared = Arc::<Shared>::default();
    (VideoViews(shared.clone()), VideoStage(shared))
}

// ── The screen's side ───────────────────────────────────────────────────────

/// Opens views on the pictures of the call.
#[derive(Debug, Clone)]
pub struct VideoViews(Arc<Shared>);

impl VideoViews {
    /// A view of `source` in the call of `session`, not visible until
    /// [`VideoView::show`]. Several views of one source share one stream.
    pub fn open(&self, session: SessionId, source: VideoSource) -> VideoView {
        self.view(Key::Call(session, source))
    }

    /// A view of this computer's camera, whether it is in a call or not. The
    /// camera is on while such a view is visible.
    pub fn preview(&self) -> VideoView {
        self.view(Key::Preview)
    }

    /// The engine's end of these views, for a test that plays the engine.
    #[cfg(any(test, feature = "test-support"))]
    pub fn stage(&self) -> VideoStage {
        VideoStage(self.0.clone())
    }

    fn view(&self, key: Key) -> VideoView {
        let wake = Arc::new(Notify::new());
        let mut state = self.0.state();
        let id = state.id();
        state.views.insert(
            id,
            View {
                key,
                size: None,
                mirrored: false,
                picture: None,
                seen: 0,
                showing: false,
                wake: wake.clone(),
            },
        );
        drop(state);
        self.0.wanted.notify_one();
        VideoView {
            shared: self.0.clone(),
            id,
            wake,
        }
    }
}

/// One place on the screen that shows a source; dropping it closes it.
#[derive(Debug)]
pub struct VideoView {
    shared: Arc<Shared>,
    id: u64,
    wake: Arc<Notify>,
}

impl VideoView {
    /// Shows pictures that fit in `size`, or none while `None` (hidden, off
    /// the visible part of the grid, minimised).
    pub fn show(&self, size: Option<PictureSize>) {
        let size = size.filter(|s| s.width > 0 && s.height > 0);
        let mut state = self.shared.state();
        let Some(view) = state.views.get_mut(&self.id) else {
            return;
        };
        if view.size == size {
            return;
        }
        view.size = size;
        // Again in the new size, also when no new frame comes (a still
        // screen).
        view.picture = None;
        view.seen = 0;
        state.wake_painter();
        drop(state);
        self.shared.wanted.notify_one();
    }

    /// Swaps left and right, as in a mirror (this user's own camera).
    pub fn mirror(&self, mirrored: bool) {
        let mut state = self.shared.state();
        let Some(view) = state.views.get_mut(&self.id) else {
            return;
        };
        if view.mirrored != mirrored {
            view.mirrored = mirrored;
            view.picture = None;
            view.seen = 0;
            state.wake_painter();
        }
    }

    /// The newest picture, once.
    pub fn take(&self) -> Option<Picture> {
        let mut state = self.shared.state();
        let picture = state.views.get_mut(&self.id)?.picture.take()?;
        state.wake_painter();
        Some(picture)
    }

    /// What its source does now.
    pub fn state(&self) -> VideoState {
        let state = self.shared.state();
        match state.views.get(&self.id) {
            Some(view) if view.showing => VideoState::Showing,
            Some(view) if state.refused.contains(&view.key) => VideoState::Refused,
            Some(View {
                key: Key::Preview, ..
            }) => state
                .preview_problem
                .map_or(VideoState::Waiting, VideoState::NoCamera),
            _ => VideoState::Waiting,
        }
    }

    /// The newest frame of its source, while pictures arrive.
    pub fn arrived(&self) -> Option<Arrived> {
        let state = self.shared.state();
        let view = state.views.get(&self.id)?;
        state.feeds.get(&view.key)?.newest
    }

    /// Waits for a new picture or state. One that came since the last wait
    /// ends it at once.
    pub async fn changed(&self) {
        self.wake.notified().await;
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        self.shared.state().views.remove(&self.id);
        self.shared.wanted.notify_one();
    }
}

// ── The engine's side ───────────────────────────────────────────────────────

/// The engine's end: what the screen wants, and where pictures go.
#[derive(Debug, Clone)]
pub struct VideoStage(Arc<Shared>);

impl VideoStage {
    /// Waits until what the views want may have changed.
    pub async fn changed(&self) {
        self.0.wanted.notified().await;
    }

    /// The sources with an open view in `session`, each with the size that
    /// covers all its visible views; `None` when none is visible.
    pub fn wanted(&self, session: SessionId) -> HashMap<VideoSource, Option<PictureSize>> {
        let mut wanted = HashMap::new();
        for view in self.0.state().views.values() {
            let Key::Call(of, source) = view.key else {
                continue;
            };
            if of != session {
                continue;
            }
            let size: &mut Option<PictureSize> = wanted.entry(source).or_default();
            *size = match (*size, view.size) {
                (Some(a), Some(b)) => Some(PictureSize {
                    width: a.width.max(b.width),
                    height: a.height.max(b.height),
                }),
                (a, b) => a.or(b),
            };
        }
        wanted
    }

    /// Whether a preview of the camera is visible.
    pub fn preview_wanted(&self) -> bool {
        let state = self.0.state();
        state
            .views
            .values()
            .any(|v| v.key == Key::Preview && v.size.is_some())
    }

    /// Why the preview shows nothing, or `None` when it can.
    pub fn preview_problem(&self, problem: Option<CameraProblem>) {
        let mut state = self.0.state();
        if state.preview_problem != problem {
            state.preview_problem = problem;
            state
                .views_of(Key::Preview)
                .for_each(|v| v.wake.notify_one());
        }
    }

    /// The thread that makes pictures: unparked when a view is ready for
    /// another one.
    pub fn set_painter(&self, painter: Option<Thread>) {
        self.0.state().painter = painter;
    }

    /// Starts feeding `source`, in place of the feed it had.
    pub fn feed(&self, session: SessionId, source: VideoSource) -> VideoFeed {
        self.start(Key::Call(session, source))
    }

    /// Starts feeding the preview, in place of the feed it had.
    pub fn preview(&self) -> VideoFeed {
        self.start(Key::Preview)
    }

    fn start(&self, key: Key) -> VideoFeed {
        let mut state = self.0.state();
        let id = state.id();
        let feed = Feed {
            id,
            over: 0,
            newest: None,
        };
        state.feeds.insert(key, feed);
        state.refused.remove(&key);
        state.restart(key);
        drop(state);
        VideoFeed {
            shared: self.0.clone(),
            key,
            id,
        }
    }

    /// Marks `source` as refused, or no longer. Whether that is new.
    pub fn refuse(&self, session: SessionId, source: VideoSource, refused: bool) -> bool {
        let key = Key::Call(session, source);
        let mut state = self.0.state();
        let changed = if refused {
            state.refused.insert(key)
        } else {
            state.refused.remove(&key)
        };
        if changed {
            state.views_of(key).for_each(|v| v.wake.notify_one());
        }
        changed
    }

    /// Forgets every refusal (the room is left).
    pub fn forget_refused(&self) {
        let mut state = self.0.state();
        let refused = std::mem::take(&mut state.refused);
        for view in state.views.values() {
            if refused.contains(&view.key) {
                view.wake.notify_one();
            }
        }
    }
}

/// A picture a view is ready for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draw {
    /// The view.
    view: u64,
    /// The size it fits in.
    pub size: PictureSize,
    /// Swap left and right.
    pub mirrored: bool,
}

/// The pictures of one source while it is received. [`VideoFeed::end`] or
/// dropping it ends them: its views wait again. One replaced by a newer feed
/// of the same source no longer reaches the views.
#[derive(Debug)]
pub struct VideoFeed {
    shared: Arc<Shared>,
    key: Key,
    id: u64,
}

impl VideoFeed {
    /// What the views that are ready for frame `number` (from 1, rising)
    /// want of it.
    pub fn ready(&self, number: u64) -> Vec<Draw> {
        let state = self.shared.state();
        if !state.current(self.key, self.id, number) {
            return Vec::new();
        }
        state
            .views
            .iter()
            .filter(|(_, v)| v.key == self.key && v.picture.is_none() && v.seen < number)
            .filter_map(|(id, v)| {
                Some(Draw {
                    view: *id,
                    size: v.size?,
                    mirrored: v.mirrored,
                })
            })
            .collect()
    }

    /// Hands a view frame `number` as it wanted it. Dropped when the view
    /// wants something else meanwhile, or is gone.
    pub fn deliver(&self, draw: Draw, number: u64, picture: Picture) {
        let mut state = self.shared.state();
        if !state.current(self.key, self.id, number) {
            return;
        }
        if let Some(view) = state
            .views
            .get_mut(&draw.view)
            .filter(|v| v.size == Some(draw.size) && v.mirrored == draw.mirrored)
        {
            view.seen = number;
            view.showing = true;
            view.picture = Some(picture);
            view.wake.notify_one();
        }
    }
}

impl VideoFeed {
    /// A new frame is there: the painting thread looks for it.
    pub fn arrived(&self, frame: Arrived) {
        let mut state = self.shared.state();
        if let Some(feed) = state.feeds.get_mut(&self.key).filter(|f| f.id == self.id) {
            feed.newest = Some(frame);
        }
        state.wake_painter();
    }

    /// The views wait for a frame after `number` (the source is off for now),
    /// also when a picture of an older one is being made.
    pub fn hold(&self, number: u64) {
        let mut state = self.shared.state();
        if let Some(feed) = state.feeds.get_mut(&self.key).filter(|f| f.id == self.id) {
            feed.over = number;
            feed.newest = None;
            state.restart(self.key);
        }
    }

    /// Ends the feed for good, also for a picture that is being made now.
    pub fn end(&self) {
        let mut state = self.shared.state();
        if state.feeds.get(&self.key).is_some_and(|f| f.id == self.id) {
            state.feeds.remove(&self.key);
            state.restart(self.key);
        }
    }
}

impl Drop for VideoFeed {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: u64) -> SessionId {
        SessionId::new(id).unwrap()
    }

    fn camera(user: i64) -> VideoSource {
        VideoSource {
            user: UserId::new(user).unwrap(),
            kind: VideoKind::Camera,
        }
    }

    fn size(width: u32, height: u32) -> PictureSize {
        PictureSize { width, height }
    }

    fn picture(size: PictureSize, shade: u8) -> Picture {
        Picture {
            size,
            bgra: vec![shade; (size.width * size.height * 4) as usize],
        }
    }

    #[test]
    fn a_source_is_wanted_in_the_size_that_covers_its_visible_views() {
        let (views, stage) = video_channel();
        assert!(stage.wanted(session(1)).is_empty());
        let tile = views.open(session(1), camera(5));
        // Open but not visible.
        assert_eq!(stage.wanted(session(1))[&camera(5)], None);
        tile.show(Some(size(320, 180)));
        let popout = views.open(session(1), camera(5));
        popout.show(Some(size(200, 400)));
        assert_eq!(
            stage.wanted(session(1))[&camera(5)],
            Some(size(320, 400)),
            "one stream for both"
        );
        popout.show(None);
        assert_eq!(stage.wanted(session(1))[&camera(5)], Some(size(320, 180)));
        // The same user id on another server is someone else.
        assert!(stage.wanted(session(2)).is_empty());
        drop((tile, popout));
        assert!(stage.wanted(session(1)).is_empty());
    }

    #[test]
    fn a_view_gets_the_next_picture_only_after_it_took_the_last() {
        let (views, stage) = video_channel();
        let view = views.open(session(1), camera(5));
        let feed = stage.feed(session(1), camera(5));
        assert!(
            feed.ready(1).is_empty(),
            "nothing is drawn for a hidden view"
        );
        let small = size(2, 2);
        view.show(Some(small));
        let [draw] = feed.ready(1)[..] else {
            panic!("one view is ready");
        };
        assert_eq!((draw.size, draw.mirrored), (small, false));
        assert_eq!(view.state(), VideoState::Waiting);
        feed.deliver(draw, 1, picture(small, 1));
        assert_eq!(view.state(), VideoState::Showing);
        assert!(feed.ready(2).is_empty(), "the first one is not taken yet");
        assert_eq!(view.take(), Some(picture(small, 1)));
        assert_eq!(view.take(), None);
        assert!(feed.ready(1).is_empty(), "it has seen frame 1");
        assert_eq!(feed.ready(2).len(), 1);
        // A new size asks for the same frame again.
        view.show(Some(size(4, 4)));
        let larger = feed.ready(1)[0];
        assert_eq!(larger.size, size(4, 4));
        // What was being drawn for the old size is dropped.
        feed.deliver(draw, 2, picture(small, 2));
        assert_eq!(view.take(), None);
        // So it is for a view that became a mirror.
        view.mirror(true);
        feed.deliver(larger, 2, picture(size(4, 4), 2));
        assert_eq!(view.take(), None);
        assert!(feed.ready(1)[0].mirrored);
    }

    /// A stream that ended, and one that was replaced (published again after
    /// a reconnect), cannot put a late picture back on the screen.
    #[test]
    fn a_feed_that_ended_or_was_replaced_shows_nothing_more() {
        let (views, stage) = video_channel();
        let view = views.open(session(1), camera(5));
        let small = size(2, 2);
        view.show(Some(small));
        let old = stage.feed(session(1), camera(5));
        let draw = old.ready(1)[0];
        let new = stage.feed(session(1), camera(5));
        assert!(old.ready(1).is_empty());
        old.deliver(draw, 1, picture(small, 1));
        assert_eq!((view.take(), view.state()), (None, VideoState::Waiting));
        new.deliver(draw, 1, picture(small, 2));
        drop(old);
        assert_eq!(view.state(), VideoState::Showing, "the new feed goes on");
        drop(new);
        assert_eq!((view.take(), view.state()), (None, VideoState::Waiting));
    }

    #[test]
    fn a_source_that_went_off_shows_nothing_until_a_newer_frame() {
        let (views, stage) = video_channel();
        let view = views.open(session(1), camera(5));
        let small = size(2, 2);
        view.show(Some(small));
        let feed = stage.feed(session(1), camera(5));
        let draw = feed.ready(1)[0];
        feed.deliver(draw, 1, picture(small, 1));
        // Frame 2 is being drawn when the source goes off.
        feed.hold(2);
        assert!(feed.ready(2).is_empty());
        feed.deliver(draw, 2, picture(small, 2));
        assert_eq!((view.take(), view.state()), (None, VideoState::Waiting));
        assert_eq!(feed.ready(3).len(), 1);
        feed.deliver(draw, 3, picture(small, 3));
        assert_eq!(view.state(), VideoState::Showing);
    }

    #[test]
    fn a_preview_is_wanted_while_visible_and_says_why_it_is_empty() {
        let (views, stage) = video_channel();
        let view = views.preview();
        assert!(!stage.preview_wanted(), "not visible yet");
        view.show(Some(size(2, 2)));
        assert!(stage.preview_wanted());
        assert!(stage.wanted(session(1)).is_empty(), "nobody else's video");
        stage.preview_problem(Some(CameraProblem::Busy));
        assert_eq!(view.state(), VideoState::NoCamera(CameraProblem::Busy));
        stage.preview_problem(None);
        let feed = stage.preview();
        assert_eq!(view.state(), VideoState::Waiting);
        feed.deliver(feed.ready(1)[0], 1, picture(size(2, 2), 1));
        assert_eq!(view.state(), VideoState::Showing);
        drop(view);
        assert!(!stage.preview_wanted());
    }

    #[test]
    fn a_refused_source_says_so_until_it_is_received() {
        let (views, stage) = video_channel();
        let view = views.open(session(1), camera(5));
        stage.refuse(session(1), camera(5), true);
        assert_eq!(view.state(), VideoState::Refused);
        let feed = stage.feed(session(1), camera(5));
        assert_eq!(view.state(), VideoState::Waiting);
        drop(feed);
        assert_eq!(view.state(), VideoState::Waiting);
        stage.refuse(session(1), camera(5), true);
        stage.forget_refused();
        assert_eq!(view.state(), VideoState::Waiting);
    }
}
