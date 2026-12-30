//! A running capture of one source: its state, its thread watched for a hang
//! and where its pictures go.

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen::{Event, Request, ScreenProblem, SourceId};
use owncord_voice_api::{PictureSize, ScreenShare};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::picture::{black, i420};
use super::rates::request;
use super::{RunningScreen, Screens};
use crate::outlets::{Outlets, PictureSink};
use crate::video::TrackFrames;

/// How a capture goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureState {
    /// No picture yet.
    Starting,
    /// Pictures of this size come.
    Running(PictureSize),
    /// It ended by itself.
    Ended(ScreenProblem),
}

/// How often a capture's thread is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// A thread silent for so long hangs in the graphics driver: it wakes twice
/// a second.
const HANGS_AFTER: Duration = Duration::from_secs(4);

/// A window that gave no picture for so long gives none before the user opens
/// it: it is minimised.
const SHOWS_WITHIN: Duration = Duration::from_secs(3);

/// A running capture of one source.
pub(crate) struct ScreenCapture {
    request: Option<Request>,
    state: Arc<Mutex<CaptureState>>,
    outlets: Arc<Outlets>,
    running: Option<Box<dyn RunningScreen>>,
    started: Instant,
    /// When the user answered the desktop's dialog, and whether with a
    /// window.
    picked: Arc<OnceLock<(Instant, bool)>>,
    /// When its thread is looked at next.
    look: Instant,
    /// It was silent at the last look. One silent look can be the computer
    /// that just woke from sleep.
    silent: bool,
}

impl fmt::Debug for ScreenCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenCapture").finish_non_exhaustive()
    }
}

fn set(state: &Mutex<CaptureState>, to: CaptureState) -> bool {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = *state != to && !matches!(*state, CaptureState::Ended(_));
    if changed {
        *state = to;
    }
    changed
}

impl ScreenCapture {
    /// Captures what `share` names, slowly when it `rests`; `changed` is
    /// notified when [`Self::state`] changes.
    pub(crate) fn start(
        from: &dyn Screens,
        share: &ScreenShare,
        rests: bool,
        changed: Arc<Notify>,
    ) -> Self {
        let state = Arc::new(Mutex::new(CaptureState::Starting));
        let outlets = Arc::<Outlets>::default();
        let picked = Arc::<OnceLock<_>>::default();
        let request = request(share, rests);
        let started = request.map_or(Err(ScreenProblem::Unsupported), |request| {
            let (state, outlets, picked) = (state.clone(), outlets.clone(), picked.clone());
            from.start(
                request,
                Box::new(move |event| {
                    let news = match event {
                        Event::Picked { window } => picked.set((Instant::now(), window)).is_ok(),
                        Event::Picture(picture) if picture.size.width < 2 || picture.size.height < 2 => false,
                        Event::Picture(picture) => match i420(&picture) {
                            Some(buffer) => {
                                let news = set(&state, CaptureState::Running(size_of(&buffer)));
                                outlets.give(buffer);
                                news
                            }
                            None => {
                                tracing::warn!(target: "owncord_voice", "a picture of the screen makes no sense");
                                set(&state, CaptureState::Ended(ScreenProblem::Failed))
                            }
                        },
                        Event::Started(started) => {
                            tracing::info!(target: "owncord_voice", card = %started.card, duplication = started.duplication, "a screen is captured");
                            false
                        }
                        Event::Ended(problem) => set(&state, CaptureState::Ended(problem)),
                        _ => false,
                    };
                    if news {
                        changed.notify_one();
                    }
                }),
            )
        });
        let running = match started {
            Ok(running) => Some(running),
            Err(problem) => {
                set(&state, CaptureState::Ended(problem));
                None
            }
        };
        Self {
            request,
            state,
            outlets,
            running,
            started: Instant::now(),
            picked,
            look: Instant::now() + LOOK_EVERY,
            silent: false,
        }
    }

    /// Goes on with `share`; `false` when that needs another capture.
    pub(crate) fn follow(&mut self, share: &ScreenShare, rests: bool) -> bool {
        let same = match (request(share, rests), self.request) {
            (Some(new), Some(old)) => {
                let changed = Request {
                    shape: new.shape,
                    cursor: new.cursor,
                    ..old
                };
                new == changed
            }
            (new, old) => new == old,
        };
        if same {
            self.reshape(share, rests);
        }
        same
    }

    /// Goes on with the size, rate and pointer of `share`, whatever that
    /// shares.
    pub(crate) fn reshape(&mut self, share: &ScreenShare, rests: bool) {
        let (Some(new), Some(old)) = (request(share, rests), &mut self.request) else {
            return;
        };
        if new.shape != old.shape {
            old.shape = new.shape;
            if let Some(running) = &self.running {
                running.set_shape(new.shape);
            }
        }
        if new.cursor != old.cursor {
            old.cursor = new.cursor;
            if let Some(running) = &self.running {
                running.set_cursor(new.cursor);
            }
        }
    }

    /// Nothing came of the question `next` was for: this one goes on, and is
    /// what is shared under that name.
    pub(crate) fn stay_for(&mut self, next: &Self) {
        if let (Some(request), Some(next)) = (&mut self.request, next.request) {
            *request = Request {
                shape: request.shape,
                cursor: request.cursor,
                ..next
            };
        }
    }

    /// The user did not answer the desktop's own dialog yet.
    pub(crate) fn asks(&self) -> bool {
        let portal = |r: &Request| matches!(r.source, SourceId::Portal { .. });
        self.request.as_ref().is_some_and(portal) && self.picked.get().is_none()
    }

    /// When it counts as a window that shows nothing, unless a picture comes
    /// before. The desktop's own dialog may be open for longer.
    pub(crate) fn dark_at(&self) -> Option<Instant> {
        let since = match self.request.as_ref()?.source {
            SourceId::Window { .. } => self.started,
            SourceId::Portal { .. } => self.picked.get().filter(|(_, window)| *window)?.0,
            SourceId::Screen { .. } => return None,
        };
        (self.state() == CaptureState::Starting).then(|| since + SHOWS_WITHIN)
    }

    pub(crate) fn state(&self) -> CaptureState {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks whether the capture's thread hangs, when that is due.
    pub(crate) fn look(&mut self, now: Instant) {
        if now < self.look {
            return;
        }
        self.look = now + LOOK_EVERY;
        let silent = self
            .running
            .as_ref()
            .is_some_and(|r| r.silent_for() >= HANGS_AFTER);
        if silent && self.silent {
            tracing::warn!(target: "owncord_voice", "the screen capture hangs");
            set(&self.state, CaptureState::Ended(ScreenProblem::Failed));
        }
        self.silent = silent;
    }

    /// When [`Self::look`] is due.
    pub(crate) fn deadline(&self) -> Instant {
        self.look
    }

    /// Sends the pictures to `sink` from now on, or nowhere.
    pub(crate) fn send_to(&self, sink: Option<Arc<dyn PictureSink>>) {
        self.outlets.send_to(sink);
    }

    /// How many pictures it gave so far.
    pub(crate) fn given(&self) -> u64 {
        self.outlets.given()
    }

    /// Black goes out, unless this capture gave a picture already.
    pub(crate) fn blank(&self, size: PictureSize) {
        if self.state() == CaptureState::Starting {
            self.outlets.give(black(size.width, size.height));
        }
    }

    /// The pictures go nowhere, until they are sent or shown again.
    pub(crate) fn hide(&self) {
        self.outlets.clear();
    }

    /// Sends only a few pictures from now on, or all of them.
    pub(crate) fn rest(&self, rests: bool) {
        self.outlets.rest(rests);
    }

    /// Shows the pictures on these tracks from now on.
    pub(crate) fn show_on(&self, tracks: Vec<TrackFrames>) {
        self.outlets.show_on(tracks);
    }
}

impl Drop for ScreenCapture {
    /// The capture's thread may give a little more; it goes nowhere.
    fn drop(&mut self) {
        self.hide();
    }
}

pub(super) fn size_of(buffer: &I420Buffer) -> PictureSize {
    let buffer: &dyn livekit::webrtc::prelude::VideoBuffer = buffer;
    PictureSize {
        width: buffer.width(),
        height: buffer.height(),
    }
}
