//! The engine's side of the pictures: what the views want, and the feeds
//! that bring a source to them.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::Thread;

use owncord_proto::SessionId;

use super::{Arrived, CameraProblem, Feed, Key, Picture, PictureSize, Shared, VideoSource};

/// The engine's end: what the screen wants, and where pictures go.
#[derive(Debug, Clone)]
pub struct VideoStage(pub(super) Arc<Shared>);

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
        self.visible(Key::Preview)
    }

    /// Whether the user points the camera at a code.
    pub fn scan_wanted(&self) -> bool {
        self.visible(Key::Scan)
    }

    fn visible(&self, key: Key) -> bool {
        let state = self.0.state();
        state
            .views
            .values()
            .any(|v| v.key == key && v.size.is_some())
    }

    /// Why the preview shows nothing, or `None` when it can.
    pub fn preview_problem(&self, problem: Option<CameraProblem>) {
        self.problem(Key::Preview, problem);
    }

    /// As [`Self::preview_problem`], for the scan.
    pub fn scan_problem(&self, problem: Option<CameraProblem>) {
        self.problem(Key::Scan, problem);
    }

    fn problem(&self, key: Key, problem: Option<CameraProblem>) {
        let mut state = self.0.state();
        let before = match problem {
            Some(problem) => state.problems.insert(key, problem),
            None => state.problems.remove(&key),
        };
        if before != problem {
            state.views_of(key).for_each(|v| v.wake.notify_one());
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

    /// As [`Self::preview`], for the scan.
    pub fn scan(&self) -> VideoFeed {
        self.start(Key::Scan)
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
