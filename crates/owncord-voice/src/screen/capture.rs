//! A running capture of one source: its state, its thread watched for a hang
//! and where its pictures go.

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen::{Event, Output, Picture, Request, ScreenProblem, Size, SourceId};
use owncord_voice_api::{PictureSize, ScreenShare};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::control::Held;
use super::drive::{Drive, Rules};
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
    running: Option<Arc<dyn RunningScreen>>,
    /// Only for one that gives video.
    drive: Option<Drive>,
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

/// Where what the capture's thread tells goes.
#[derive(Clone)]
struct Taker {
    state: Arc<Mutex<CaptureState>>,
    outlets: Arc<Outlets>,
    picked: Arc<OnceLock<(Instant, bool)>>,
    /// Only for one that gives video; its pictures are small ones then.
    rules: Option<Arc<Rules>>,
    changed: Arc<Notify>,
}

impl Taker {
    fn take(&self, event: Event<'_>) {
        let news = match event {
            Event::Picked { window } => self.picked.set((Instant::now(), window)).is_ok(),
            Event::Picture(picture) if picture.size.width < 2 || picture.size.height < 2 => false,
            Event::Picture(picture) => self.picture(&picture),
            Event::Encoded(picture) => {
                if let Some(rules) = &self.rules {
                    rules.sent(&picture);
                }
                self.outlets.give_ready(&picture);
                let Size { width, height } = picture.size;
                self.set(CaptureState::Running(PictureSize { width, height }))
            }
            Event::Started(started) => {
                tracing::info!(target: "owncord_voice", card = %started.card, encoder = started.encoder, duplication = started.duplication, "a screen is captured");
                false
            }
            Event::Ended(problem) => self.set(CaptureState::Ended(problem)),
            _ => false,
        };
        if news {
            self.changed.notify_one();
        }
    }

    fn picture(&self, picture: &Picture<'_>) -> bool {
        match i420(picture) {
            Some(buffer) if self.rules.is_some() => {
                self.outlets.give_own(buffer);
                false
            }
            Some(buffer) => {
                let news = self.set(CaptureState::Running(size_of(&buffer)));
                self.outlets.give(buffer);
                news
            }
            // The user's own tile alone goes without.
            None if self.rules.is_some() => false,
            None => {
                tracing::warn!(target: "owncord_voice", "a picture of the screen makes no sense");
                self.set(CaptureState::Ended(ScreenProblem::Failed))
            }
        }
    }

    fn set(&self, to: CaptureState) -> bool {
        set(&self.state, to)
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
    /// Captures what `share` names, slowly when it `rests`, as pictures or as
    /// video; `changed` is notified when [`Self::state`] changes.
    pub(crate) fn start(
        from: &dyn Screens,
        share: &ScreenShare,
        output: Output,
        rests: bool,
        changed: Arc<Notify>,
    ) -> Self {
        let taker = Taker {
            state: Arc::new(Mutex::new(CaptureState::Starting)),
            outlets: Arc::default(),
            picked: Arc::default(),
            rules: (output == Output::Video).then(|| Arc::new(Rules::new(share))),
            changed,
        };
        let Taker {
            state,
            outlets,
            picked,
            rules,
            ..
        } = taker.clone();
        let request = request(share, output, rests);
        let started = request.map_or(Err(ScreenProblem::Unsupported), |request| {
            from.start(request, Box::new(move |event| taker.take(event)))
        });
        let running = match started {
            Ok(running) => Some(Arc::from(running)),
            Err(problem) => {
                set(&state, CaptureState::Ended(problem));
                None
            }
        };
        let drive = rules.zip(running.clone());
        let drive =
            drive.map(|(rules, running)| Drive::new(*share, rules, running, outlets.clone()));
        Self {
            request,
            state,
            outlets,
            running,
            drive,
            started: Instant::now(),
            picked,
            look: Instant::now() + LOOK_EVERY,
            silent: false,
        }
    }

    /// Goes on with `share`; `false` when that needs another capture.
    pub(crate) fn follow(&mut self, share: &ScreenShare, output: Output, rests: bool) -> bool {
        let same = match (request(share, output, rests), self.request) {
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
        let Some(old) = &mut self.request else {
            return;
        };
        let Some(new) = request(share, old.output, rests) else {
            return;
        };
        if let Some(drive) = &mut self.drive {
            old.shape = new.shape;
            drive.follow(*share);
        } else if new.shape != old.shape {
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

    /// What it gives; `None` when it never began.
    pub(crate) fn output(&self) -> Option<Output> {
        self.request.map(|request| request.output)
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
        if self.outlets.send_to(sink) {
            self.begin_again();
        }
    }

    fn begin_again(&self) {
        if let Some(drive) = &self.drive {
            drive.begin_again();
        }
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
    pub(crate) fn rest(&mut self, rests: bool) {
        self.outlets.rest(rests);
        if let Some(drive) = &mut self.drive {
            drive.rest(rests);
        }
    }

    /// The user looks at their own tile, or not: beside video its pictures
    /// are made only for that.
    pub(crate) fn preview(&mut self, wanted: bool) {
        if let Some(drive) = &mut self.drive {
            drive.preview(wanted);
        }
    }

    /// Makes at most this of it, in bit/s: libwebrtc sees to that only for
    /// what it encodes itself.
    pub(crate) fn allow(&mut self, most: u64) {
        if let Some(drive) = &mut self.drive {
            drive.allow(most);
        }
    }

    /// What its video is held back by.
    pub(crate) fn held(&self) -> Option<Held> {
        self.drive.as_ref().and_then(Drive::held)
    }

    /// The call lost pictures of it.
    pub(crate) fn broken(&self) {
        self.outlets.broken();
        self.begin_again();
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
