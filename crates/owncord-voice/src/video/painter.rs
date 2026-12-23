//! The `oc-video` thread: turns the newest frame of every received source
//! into pictures for the views that are ready for one.
//!
//! Nothing queues. A track keeps only its newest frame, and a view gets the
//! next picture after it took the last one, so a slow screen costs frames,
//! never memory or delay.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use owncord_voice_api::{Arrived, VideoFeed, VideoStage};

use super::{Frame, convert};

#[derive(Default)]
struct Newest {
    /// Counts the frames that were kept.
    number: u64,
    frame: Option<Arc<Frame>>,
    /// Frames are dropped: the media server was asked to stop sending, and
    /// the SDK blacks out what still comes.
    paused: bool,
    /// A frame that cannot be drawn was logged.
    logged: bool,
}

impl Newest {
    /// Logs a frame that cannot be drawn, once per track.
    fn cannot_draw(&mut self, why: &'static str) {
        if !std::mem::replace(&mut self.logged, true) {
            tracing::warn!(target: "owncord_voice", why, "a received video frame is not shown");
        }
    }
}

/// One received track.
struct Track {
    feed: VideoFeed,
    newest: Mutex<Newest>,
}

impl Track {
    fn newest(&self) -> MutexGuard<'_, Newest> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Tracks = Arc<Mutex<HashMap<Arc<str>, Arc<Track>>>>;

/// Owns the thread, which starts with the first track.
pub(crate) struct Painter {
    stage: VideoStage,
    tracks: Tracks,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Where the frames of one track go.
#[derive(Clone)]
pub(crate) struct TrackFrames(Arc<Track>);

impl TrackFrames {
    /// Keeps `frame` as the track's newest one.
    pub(crate) fn push(&self, frame: impl Into<Arc<Frame>>) {
        let frame = frame.into();
        let mut newest = self.0.newest();
        if newest.paused {
            return;
        }
        if !convert::fits(&frame) {
            newest.cannot_draw("too large");
            return;
        }
        newest.number += 1;
        let arrived = Arrived {
            number: newest.number,
            size: convert::sent(&frame),
        };
        newest.frame = Some(frame);
        drop(newest);
        self.0.feed.arrived(arrived);
    }
}

impl Painter {
    pub(crate) fn new(stage: VideoStage) -> Self {
        Self {
            stage,
            tracks: Tracks::default(),
            stop: Arc::default(),
            thread: None,
        }
    }

    /// Starts painting track `id`, for the views of `feed`.
    pub(crate) fn add(&mut self, id: Arc<str>, feed: VideoFeed) -> TrackFrames {
        self.start();
        let track = Arc::new(Track {
            feed,
            newest: Mutex::default(),
        });
        let old = self.tracks().insert(id, track.clone());
        if let Some(old) = old {
            old.feed.end();
        }
        TrackFrames(track)
    }

    /// Stops painting track `id`: its views wait again, at once, also when a
    /// picture of it is being made.
    pub(crate) fn remove(&self, id: &str) {
        let removed = self.tracks().remove(id);
        if let Some(track) = removed {
            track.feed.end();
        }
    }

    /// The views of track `id` wait until its next frame.
    pub(crate) fn hold(&self, id: &str) {
        if let Some(track) = self.tracks().get(id) {
            let number = track.newest().number;
            track.feed.hold(number);
        }
    }

    /// Drops the frames of track `id` from now on and forgets the newest
    /// one, or takes frames again.
    pub(crate) fn pause(&self, id: &str, paused: bool) {
        if let Some(track) = self.tracks().get(id) {
            let mut newest = track.newest();
            newest.paused = paused;
            if paused {
                newest.frame = None;
            }
        }
    }

    /// Ends the thread and waits for it: at most one picture.
    pub(crate) async fn close(&mut self) {
        let tracks = std::mem::take(&mut *self.tracks());
        tracks.values().for_each(|t| t.feed.end());
        self.stop.store(true, Ordering::Release);
        self.stage.set_painter(None);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }

    fn tracks(&self) -> MutexGuard<'_, HashMap<Arc<str>, Arc<Track>>> {
        self.tracks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn start(&mut self) {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let (tracks, stop) = (self.tracks.clone(), self.stop.clone());
        let spawned = std::thread::Builder::new()
            .name("oc-video".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if !paint(&tracks, &stop) {
                        std::thread::park();
                    }
                }
            });
        match spawned {
            Ok(thread) => {
                self.stage.set_painter(Some(thread.thread().clone()));
                self.thread = Some(thread);
            }
            Err(e) => {
                tracing::warn!(target: "owncord_voice", error = %e, "video thread did not start");
            }
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
    }
}

/// One round over the tracks: a picture for every view that is ready.
/// Whether there was one.
fn paint(tracks: &Tracks, stop: &AtomicBool) -> bool {
    let now: Vec<_> = tracks
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .cloned()
        .collect();
    let mut painted = false;
    for track in now {
        let (number, frame) = {
            let newest = track.newest();
            (newest.number, newest.frame.clone())
        };
        let Some(frame) = frame else { continue };
        for draw in track.feed.ready(number) {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            // A frame that cannot be drawn must not end the thread.
            let made =
                std::panic::catch_unwind(AssertUnwindSafe(|| convert::picture(&frame, draw)));
            if let Ok(Some(picture)) = made {
                track.feed.deliver(draw, number, picture);
                painted = true;
                continue;
            }
            // Not again for this frame.
            let mut newest = track.newest();
            newest.cannot_draw("it cannot be converted");
            if newest.number == number {
                newest.frame = None;
            }
            break;
        }
    }
    painted
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::time::Duration;

    use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
    use owncord_proto::{SessionId, UserId};
    use owncord_voice_api::{
        Picture, PictureSize, VideoKind, VideoSource, VideoState, VideoView, video_channel,
    };

    use super::*;

    const CAMERA: VideoKind = VideoKind::Camera;

    fn session() -> SessionId {
        SessionId::new(1).unwrap()
    }

    fn source() -> VideoSource {
        VideoSource {
            user: UserId::new(5).unwrap(),
            kind: CAMERA,
        }
    }

    fn size(width: u32, height: u32) -> PictureSize {
        PictureSize { width, height }
    }

    /// A frame of one grey shade.
    fn frame(luma: u8) -> Frame {
        let mut buffer = I420Buffer::new(64, 32);
        let (y, u, v) = buffer.data_mut();
        y.fill(luma);
        u.fill(128);
        v.fill(128);
        VideoFrame::new(VideoRotation::VideoRotation0, Box::new(buffer))
    }

    async fn next(view: &VideoView) -> Picture {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(picture) = view.take() {
                    return picture;
                }
                view.changed().await;
            }
        })
        .await
        .expect("a picture")
    }

    #[tokio::test]
    async fn views_get_the_newest_frame_each_in_its_own_size() {
        let (views, stage) = video_channel();
        let mut painter = Painter::new(stage.clone());
        let tile = views.open(session(), source());
        tile.show(Some(size(16, 16)));
        let frames = painter.add("TR_a".into(), stage.feed(session(), source()));
        frames.push(frame(16));
        let first = next(&tile).await;
        assert_eq!((first.size, first.bgra[0]), (size(16, 8), 0));
        // A pop-out that opens on a still picture shows it at once.
        let popout = views.open(session(), source());
        popout.show(Some(size(64, 64)));
        assert_eq!(next(&popout).await.size, size(64, 32));
        // Three frames come before the tile takes one. It may get one that
        // was already in the making (G-744), but always ends on the newest.
        for luma in [16, 16, 235] {
            frames.push(frame(luma));
        }
        let mut last = next(&tile).await;
        for _ in 0..2 {
            if last.bgra[0] == 0 {
                last = next(&tile).await;
            }
        }
        assert_eq!(last.bgra[0], 255);
        painter.close().await;
    }

    #[tokio::test]
    async fn a_picture_in_the_making_does_not_outlive_its_track() {
        let (views, stage) = video_channel();
        let mut painter = Painter::new(stage.clone());
        let tile = views.open(session(), source());
        tile.show(Some(size(16, 16)));
        let frames = painter.add("TR_a".into(), stage.feed(session(), source()));
        frames.push(frame(235));
        next(&tile).await;
        assert_eq!(tile.state(), VideoState::Showing);
        // The reader and the painting thread still hold the track.
        let draw = frames.0.feed.ready(9)[0];
        painter.remove("TR_a");
        assert_eq!(tile.state(), VideoState::Waiting);
        frames.push(frame(235));
        let late = Picture {
            size: size(16, 8),
            bgra: Vec::new(),
        };
        let feed = &frames.0.feed;
        assert_eq!(feed.ready(9), []);
        feed.deliver(draw, 9, late);
        assert!(tile.take().is_none());
        assert_eq!(tile.state(), VideoState::Waiting);
        painter.close().await;
    }

    #[tokio::test]
    async fn a_paused_track_drops_the_frames_the_sdk_blacks_out() {
        let (views, stage) = video_channel();
        let mut painter = Painter::new(stage.clone());
        let tile = views.open(session(), source());
        let frames = painter.add("TR_a".into(), stage.feed(session(), source()));
        frames.push(frame(235));
        painter.pause("TR_a", true);
        frames.push(frame(16));
        tile.show(Some(size(16, 16)));
        painter.pause("TR_a", false);
        frames.push(frame(235));
        assert_eq!(next(&tile).await.bgra[0], 255);
        painter.close().await;
    }
}
