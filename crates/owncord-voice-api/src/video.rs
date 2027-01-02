//! The pictures of a call, between the engine and the screen (section 9.6).
//!
//! Pictures do not go through the output queue: that one is ordered and
//! lossless, and a picture nobody has drawn yet is worthless once the next
//! one is there. Each place on the screen that shows a participant's camera
//! or screen opens a [`VideoView`]: the engine receives a source only while
//! a view of it is open, in the size the largest one needs, and each view
//! holds the newest picture until it is taken.

mod info;
mod stage;
mod views;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::Thread;

use owncord_proto::{SessionId, UserId};
use tokio::sync::Notify;

use self::info::Infos;
use crate::camera::CameraProblem;
pub use info::{InfoWatch, StreamCopy, StreamInfo, StreamLimit};
pub use stage::{Draw, VideoFeed, VideoStage};
pub use views::{VideoView, VideoViews};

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
    /// The camera that looks away from the user, for a code in front of it.
    Scan,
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
    /// Why the preview or the scan shows nothing.
    problems: HashMap<Key, CameraProblem>,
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
    fn a_scan_and_a_preview_know_nothing_of_each_other() {
        let (views, stage) = video_channel();
        let (preview, scan) = (views.preview(), views.scan());
        scan.show(Some(size(2, 2)));
        assert!(stage.scan_wanted() && !stage.preview_wanted());
        stage.scan_problem(Some(CameraProblem::Busy));
        assert_eq!(scan.state(), VideoState::NoCamera(CameraProblem::Busy));
        assert_eq!(preview.state(), VideoState::Waiting);
        stage.scan_problem(None);
        let feed = stage.scan();
        feed.deliver(feed.ready(1)[0], 1, picture(size(2, 2), 1));
        assert_eq!(scan.state(), VideoState::Showing);
        assert_eq!(preview.state(), VideoState::Waiting);
        drop(scan);
        assert!(!stage.scan_wanted());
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
