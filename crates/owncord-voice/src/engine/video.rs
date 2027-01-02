//! Remote video of the live room: which sources are asked for, and their
//! tracks on the way to the screen.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use owncord_proto::{SessionId, UserId};
use owncord_voice_api::{
    CameraProblem, PictureSize, StreamInfo, VideoKind, VideoSource, VideoStage,
};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::task::LiveRoom;
use crate::room::{FrameStream, VideoSignal, WantedVideo};
use crate::video::{Painter, TrackFrames};

/// How long less must be wanted of a source (a smaller tile, a hidden one, a
/// closed view) before the media server hears of it. Scrolling, dragging a
/// window's edge or moving a tile to a window of its own then changes
/// nothing. More is asked for at once.
pub(crate) const LESS_AFTER: Duration = Duration::from_millis(500);

/// The painter's name for a track that comes from this computer: no track id
/// of a room.
const PREVIEW: &str = "preview";

/// As [`PREVIEW`], for the scan.
const SCAN: &str = "scan";

/// One of this client's own videos in the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Own {
    Camera,
    Screen,
}

impl Own {
    /// As [`PREVIEW`].
    fn name(self) -> &'static str {
        match self {
            Self::Camera => "own camera",
            Self::Screen => "own screen",
        }
    }

    fn kind(self) -> VideoKind {
        match self {
            Self::Camera => VideoKind::Camera,
            Self::Screen => VideoKind::Screen,
        }
    }
}

/// Sizes are asked for in steps of this many pixels.
const SIZE_STEP: u32 = 32;

/// Copies one remote track's decoded frames to the painter.
async fn read_frames(mut frames: FrameStream, to: TrackFrames) {
    while let Some(frame) = frames.next().await {
        to.push(frame);
    }
}

/// What the room is asked for now.
#[derive(Default)]
struct Asked {
    size: Option<PictureSize>,
    /// Since when less is wanted.
    less_since: Option<Instant>,
}

struct Track {
    source: VideoSource,
    /// Its sender switched it off for now.
    muted: bool,
    reader: AbortHandle,
}

/// The remote video of one live room.
#[derive(Default)]
pub(super) struct LiveVideo {
    asked: HashMap<VideoSource, Asked>,
    tracks: HashMap<Arc<str>, Track>,
}

impl LiveVideo {
    /// Takes in what the screen wants. The answer is what to ask of the
    /// room, when that changes now.
    fn plan(&mut self, wanted: &WantedVideo, now: Instant) -> Option<WantedVideo> {
        let mut changed = false;
        for (source, size) in wanted {
            let size = size.map(stepped);
            let asked = self.asked.entry(*source).or_insert_with(|| {
                changed = true;
                Asked::default()
            });
            let covering = cover(asked.size, size);
            if covering != asked.size {
                asked.size = covering;
                changed = true;
            }
            changed |= asked.less(size != covering, now) && {
                asked.size = size;
                true
            };
        }
        self.asked.retain(|source, asked| {
            let keep = wanted.contains_key(source) || !asked.less(true, now);
            changed |= !keep;
            keep
        });
        changed.then(|| self.asked.iter().map(|(s, a)| (*s, a.size)).collect())
    }

    /// When a source is due to be asked for in less.
    pub(super) fn deadline(&self) -> Option<Instant> {
        let due = self.asked.values().filter_map(|a| a.less_since);
        due.min().map(|since| since + LESS_AFTER)
    }
}

impl LiveVideo {
    /// Whether the frames of `track` go to the screen now.
    fn shows(&self, track: &Track) -> bool {
        let asked = self.asked.get(&track.source);
        !track.muted && asked.is_some_and(|a| a.size.is_some())
    }
}

impl Asked {
    /// Whether less has been wanted for long enough.
    fn less(&mut self, less: bool, now: Instant) -> bool {
        if !less {
            self.less_since = None;
            return false;
        }
        let since = *self.less_since.get_or_insert(now);
        let due = now >= since + LESS_AFTER;
        if due {
            self.less_since = None;
        }
        due
    }
}

fn stepped(size: PictureSize) -> PictureSize {
    let step = |v: u32| v.checked_next_multiple_of(SIZE_STEP).unwrap_or(v);
    PictureSize {
        width: step(size.width),
        height: step(size.height),
    }
}

/// The size that covers both.
fn cover(a: Option<PictureSize>, b: Option<PictureSize>) -> Option<PictureSize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(PictureSize {
            width: a.width.max(b.width),
            height: a.height.max(b.height),
        }),
        (a, b) => a.or(b),
    }
}

/// The engine's side of the screen's views, kept over rooms and calls.
pub(super) struct Video {
    stage: VideoStage,
    painter: Painter,
}

impl Video {
    pub(super) fn new(stage: VideoStage) -> Self {
        Self {
            painter: Painter::new(stage.clone()),
            stage,
        }
    }

    /// Waits until the views want something else.
    pub(super) async fn changed(&self) {
        self.stage.changed().await;
    }

    /// Asks the live `room` of a call in `session` for what the views want,
    /// when that changes now.
    /// This client's own (`me`) come from here, not from the room.
    pub(super) fn ask(
        &self,
        session: SessionId,
        me: UserId,
        live: &mut LiveVideo,
        room: &LiveRoom,
    ) {
        let mut wanted = self.stage.wanted(session);
        wanted.retain(|source, _| source.user != me);
        let Some(plan) = live.plan(&wanted, Instant::now()) else {
            return;
        };
        // What still comes of a hidden source is black: dropped from before
        // the room hears of it until after.
        self.pause_hidden(live);
        let refused = room.receive_video(plan);
        self.show_visible(live);
        for source in refused {
            self.refused(session, source);
        }
    }

    fn pause_hidden(&self, live: &LiveVideo) {
        for (sid, track) in &live.tracks {
            if !live.shows(track) {
                self.painter.pause(sid, true);
            }
        }
    }

    fn show_visible(&self, live: &LiveVideo) {
        for (sid, track) in &live.tracks {
            if live.shows(track) {
                self.painter.pause(sid, false);
            }
        }
    }

    fn refused(&self, session: SessionId, source: VideoSource) {
        if self.stage.refuse(session, source, true) {
            tracing::warn!(target: "owncord_voice", "a remote video track is not end-to-end encrypted: not shown");
        }
    }

    pub(super) fn signal(
        &mut self,
        session: SessionId,
        live: &mut LiveVideo,
        readers: &mut JoinSet<()>,
        signal: VideoSignal,
    ) {
        match signal {
            VideoSignal::Started {
                sid,
                source,
                muted,
                frames,
            } => {
                // One track per source: a newer one replaces the old, and a
                // sender with more costs no more.
                let old = live
                    .tracks
                    .iter()
                    .filter(|(s, t)| **s == sid || t.source == source);
                let old: Vec<_> = old.map(|(sid, _)| sid.clone()).collect();
                old.iter().for_each(|sid| self.ended(live, sid));
                let feed = self.stage.feed(session, source);
                let to = self.painter.add(sid.clone(), feed);
                let reader = readers.spawn(read_frames(frames, to));
                let track = Track {
                    source,
                    muted,
                    reader,
                };
                self.painter.pause(&sid, !live.shows(&track));
                live.tracks.insert(sid, track);
            }
            VideoSignal::Ended { sid } => self.ended(live, &sid),
            VideoSignal::Muted { sid, muted } => {
                let Some(track) = live.tracks.get_mut(&sid) else {
                    return;
                };
                track.muted = muted;
                let shown = live.tracks.get(&sid).is_some_and(|t| live.shows(t));
                self.painter.pause(&sid, !shown);
                if muted {
                    self.painter.hold(&sid);
                }
            }
            VideoSignal::Refused(source) => self.refused(session, source),
            VideoSignal::Gone(source) => {
                self.stage.refuse(session, source, false);
            }
        }
    }

    fn ended(&self, live: &mut LiveVideo, sid: &str) {
        if let Some(track) = live.tracks.remove(sid) {
            track.reader.abort();
            self.painter.remove(sid);
        }
    }

    /// Shows `me`'s own video, for as long as [`Self::no_own`] is not called.
    pub(super) fn own(&mut self, session: SessionId, me: UserId, own: Own) -> TrackFrames {
        let source = VideoSource {
            user: me,
            kind: own.kind(),
        };
        let feed = self.stage.feed(session, source);
        self.painter.add(own.name().into(), feed)
    }

    pub(super) fn no_own(&self, own: Own) {
        self.painter.remove(own.name());
    }

    /// Whether a view shows this client's `own` in a call in `session`.
    pub(super) fn own_wanted(&self, session: SessionId, me: UserId, own: Own) -> bool {
        let wanted = self.stage.wanted(session);
        let kind = own.kind();
        wanted
            .get(&VideoSource { user: me, kind })
            .is_some_and(Option::is_some)
    }

    /// The sources whose [`StreamInfo`] shows.
    pub(super) fn infos_wanted(&self, session: SessionId) -> HashSet<VideoSource> {
        self.stage.infos_wanted(session)
    }

    pub(super) fn tell_info(&self, session: SessionId, source: VideoSource, info: StreamInfo) {
        self.stage.tell_info(session, source, info);
    }

    /// Whether the screen shows a preview of the camera.
    pub(super) fn preview_wanted(&self) -> bool {
        self.stage.preview_wanted()
    }

    pub(super) fn preview(&mut self) -> TrackFrames {
        let feed = self.stage.preview();
        self.painter.add(PREVIEW.into(), feed)
    }

    pub(super) fn no_preview(&self) {
        self.painter.remove(PREVIEW);
    }

    pub(super) fn preview_problem(&self, problem: Option<CameraProblem>) {
        self.stage.preview_problem(problem);
    }

    /// Whether the user points the camera at a code.
    pub(super) fn scan_wanted(&self) -> bool {
        self.stage.scan_wanted()
    }

    pub(super) fn scan(&mut self) -> TrackFrames {
        self.stage.scan_problem(None);
        let feed = self.stage.scan();
        self.painter.add(SCAN.into(), feed)
    }

    /// The scan shows nothing from now on, because of `problem`.
    pub(super) fn no_scan(&self, problem: Option<CameraProblem>) {
        self.painter.remove(SCAN);
        self.stage.scan_problem(problem);
    }

    /// The room is left: its views wait again.
    pub(super) fn release(&self, live: LiveVideo) {
        for (sid, track) in live.tracks {
            track.reader.abort();
            self.painter.remove(&sid);
        }
        self.stage.forget_refused();
    }

    /// Ends the painting thread.
    pub(super) async fn close(&mut self) {
        self.painter.close().await;
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    fn camera(user: i64) -> VideoSource {
        VideoSource {
            user: UserId::new(user).unwrap(),
            kind: VideoKind::Camera,
        }
    }

    fn size(width: u32, height: u32) -> Option<PictureSize> {
        Some(PictureSize { width, height })
    }

    fn wanted(list: &[(i64, Option<PictureSize>)]) -> WantedVideo {
        list.iter().map(|(u, s)| (camera(*u), *s)).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn more_is_asked_at_once_and_less_after_a_while() {
        let mut live = LiveVideo::default();
        let now = Instant::now;
        let small = wanted(&[(5, size(320, 192))]);
        let large = wanted(&[(5, size(640, 384))]);
        assert_eq!(live.plan(&small, now()), Some(small.clone()));
        assert_eq!(live.plan(&small, now()), None, "nothing new");
        assert_eq!(live.plan(&large, now()), Some(large.clone()));

        // Smaller for a moment (a window's edge is dragged), then large.
        assert_eq!(live.plan(&small, now()), None);
        assert_eq!(live.deadline(), Some(now() + LESS_AFTER));
        tokio::time::advance(LESS_AFTER / 2).await;
        assert_eq!(live.plan(&large, now()), None);
        assert_eq!(live.deadline(), None);

        // Smaller for good, then hidden, then closed.
        for less in [small, wanted(&[(5, None)]), wanted(&[])] {
            assert_eq!(live.plan(&less, now()), None);
            tokio::time::advance(LESS_AFTER).await;
            assert_eq!(live.plan(&less, now()), Some(less));
            assert_eq!(live.deadline(), None);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_view_that_moves_to_another_window_keeps_its_stream() {
        let mut live = LiveVideo::default();
        let both = wanted(&[(5, size(320, 192)), (6, None)]);
        assert_eq!(live.plan(&both, Instant::now()), Some(both.clone()));
        // The tile closes before the window of its own opens.
        assert_eq!(live.plan(&wanted(&[(6, None)]), Instant::now()), None);
        tokio::time::advance(LESS_AFTER / 2).await;
        assert_eq!(live.plan(&both, Instant::now()), None);
        tokio::time::advance(LESS_AFTER * 2).await;
        assert_eq!(live.plan(&both, Instant::now()), None);
    }

    #[test]
    fn sizes_are_asked_in_steps() {
        let step = |w, h| {
            stepped(PictureSize {
                width: w,
                height: h,
            })
        };
        assert_eq!(Some(step(321, 180)), size(352, 192));
        assert_eq!(Some(step(320, 192)), size(320, 192));
        assert_eq!(Some(step(u32::MAX, 1)), size(u32::MAX, 32));
    }
}
