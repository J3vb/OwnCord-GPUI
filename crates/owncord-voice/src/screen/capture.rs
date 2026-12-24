//! A running capture of one source: its state, its thread watched for a hang
//! and where its pictures go.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen::{Event, Request, ScreenProblem, SourceId};
use owncord_voice_api::{PictureSize, ScreenShare};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::picture::i420;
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

/// A running capture of one source.
pub(crate) struct ScreenCapture {
    request: Option<Request>,
    state: Arc<Mutex<CaptureState>>,
    outlets: Arc<Outlets>,
    running: Option<Box<dyn RunningScreen>>,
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
        let request = request(share, rests);
        let started = request.map_or(Err(ScreenProblem::Unsupported), |request| {
            let (state, outlets) = (state.clone(), outlets.clone());
            from.start(
                request,
                Box::new(move |event| {
                    let news = match event {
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
            look: Instant::now() + LOOK_EVERY,
            silent: false,
        }
    }

    /// Goes on with `share`; `false` when that needs another capture.
    pub(crate) fn follow(&mut self, share: &ScreenShare, rests: bool) -> bool {
        let new = request(share, rests);
        if new == self.request {
            return true;
        }
        let (Some(new), Some(old)) = (new, &mut self.request) else {
            return false;
        };
        if new
            != (Request {
                shape: new.shape,
                ..*old
            })
        {
            return false;
        }
        old.shape = new.shape;
        if let Some(running) = &self.running {
            running.set_shape(new.shape);
        }
        true
    }

    /// Goes on with the size and rate of `share`, whatever that shares.
    pub(crate) fn reshape(&mut self, share: &ScreenShare, rests: bool) {
        if let (Some(new), Some(old)) = (request(share, rests), &mut self.request)
            && new.shape != old.shape
        {
            old.shape = new.shape;
            if let Some(running) = &self.running {
                running.set_shape(new.shape);
            }
        }
    }

    /// Nothing came of the question `next` was for: this one goes on, and is
    /// what is shared under that name.
    pub(crate) fn stay_for(&mut self, next: &Self) {
        if let (Some(request), Some(next)) = (&mut self.request, next.request) {
            *request = Request {
                shape: request.shape,
                ..next
            };
        }
    }

    /// The desktop asks the user what to share, and has no answer yet.
    pub(crate) fn asks(&self) -> bool {
        let desktop = |r: &Request| matches!(r.source, SourceId::Portal { .. });
        self.request.as_ref().is_some_and(desktop) && self.state() == CaptureState::Starting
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

    /// Black goes out, unless this capture gave a picture already.
    pub(crate) fn blank(&self, size: PictureSize) {
        if self.state() == CaptureState::Starting {
            let mut black = I420Buffer::new(size.width, size.height);
            let (y, u, v) = black.data_mut();
            y.fill(16);
            u.fill(128);
            v.fill(128);
            self.outlets.give(black);
        }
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
        self.outlets.clear();
    }
}

pub(super) fn size_of(buffer: &I420Buffer) -> PictureSize {
    let buffer: &dyn livekit::webrtc::prelude::VideoBuffer = buffer;
    PictureSize {
        width: buffer.width(),
        height: buffer.height(),
    }
}
