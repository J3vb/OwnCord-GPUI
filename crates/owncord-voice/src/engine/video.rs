//! Remote video of the live room: which sources are asked for, and their
//! tracks on the way to the screen.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use owncord_proto::SessionId;
use owncord_voice_api::{PictureSize, VideoSource, VideoStage};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use crate::room::{FrameStream, VideoSignal, WantedVideo};
use crate::video::{Painter, TrackFrames};

/// How long less must be wanted of a source (a smaller tile, a hidden one, a
/// closed view) before the media server hears of it. Scrolling, dragging a
/// window's edge or moving a tile to a window of its own then changes
/// nothing. More is asked for at once.
pub(crate) const LESS_AFTER: Duration = Duration::from_millis(500);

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

    /// What to ask of the live room of a call in `session`, when that
    /// changes now.
    pub(super) fn plan(&self, session: SessionId, live: &mut LiveVideo) -> Option<WantedVideo> {
        let plan = live.plan(&self.stage.wanted(session), Instant::now())?;
        for (sid, track) in &live.tracks {
            // Not visible: nothing is sent, and what still comes is black.
            let shown = plan.get(&track.source).copied().flatten().is_some();
            self.painter.pause(sid, !shown);
        }
        Some(plan)
    }

    /// Marks the sources the room refused.
    pub(super) fn refused(&self, session: SessionId, sources: &[VideoSource]) {
        for source in sources {
            tracing::warn!("a remote video track is not end-to-end encrypted: not shown");
            self.stage.refuse(session, *source, true);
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
                frames,
            } => {
                self.ended(live, &sid);
                let feed = self.stage.feed(session, source);
                let to = self.painter.add(sid.clone(), feed);
                let shown = live.asked.get(&source).is_some_and(|a| a.size.is_some());
                self.painter.pause(&sid, !shown);
                let reader = readers.spawn(read_frames(frames, to));
                live.tracks.insert(sid, Track { source, reader });
            }
            VideoSignal::Ended { sid } => self.ended(live, &sid),
            VideoSignal::Refused(source) => self.refused(session, &[source]),
            VideoSignal::Gone(source) => self.stage.refuse(session, source, false),
        }
    }

    fn ended(&self, live: &mut LiveVideo, sid: &str) {
        if let Some(track) = live.tracks.remove(sid) {
            track.reader.abort();
            self.painter.remove(sid);
        }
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
    use owncord_proto::UserId;
    use owncord_voice_api::VideoKind;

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
