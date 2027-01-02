//! The screen's side of the pictures: opening views of a source and reading
//! what each one shows.

use std::sync::Arc;

use owncord_proto::SessionId;
use tokio::sync::Notify;

use super::{Arrived, Key, Picture, PictureSize, Shared, VideoSource, VideoState, View};

#[cfg(any(test, feature = "test-support"))]
use super::VideoStage;

/// Opens views on the pictures of the call.
#[derive(Debug, Clone, Default)]
pub struct VideoViews(pub(super) Arc<Shared>);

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

    /// A view of the camera that looks away from the user, to read a code
    /// with. That camera is on while such a view is visible and nothing else
    /// uses a camera.
    pub fn scan(&self) -> VideoView {
        self.view(Key::Scan)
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
    pub(super) shared: Arc<Shared>,
    pub(super) id: u64,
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
            Some(view) => state
                .problems
                .get(&view.key)
                .map_or(VideoState::Waiting, |p| VideoState::NoCamera(*p)),
            None => VideoState::Waiting,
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
