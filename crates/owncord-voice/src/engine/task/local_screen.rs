//! This computer's shared screen, over calls and rooms: which capture runs,
//! and whose pictures go out while another one starts.

use std::sync::Arc;
use std::time::Duration;

use owncord_voice_api::{PictureSize, ScreenShare, ScreenSource};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::room::Maker;
use crate::screen::{CaptureState, Held, Output, ScreenCapture, ScreenProblem, Screens};
use crate::video::TrackFrames;

/// How often black goes out in place of the source before.
const BLACK_EVERY: Duration = Duration::from_millis(500);

/// How long the source before comes back when another one does not work.
/// Later nobody expects it on the air any more. Longer than a desktop's own
/// capture waits for its first picture.
const KEEP_FOR: Duration = Duration::from_secs(8);

/// The user picks it in the system's own dialog. That gives pictures only: to
/// go from video to pictures takes another capture, which would ask again.
fn asked(share: &ScreenShare) -> bool {
    matches!(share.source, ScreenSource::Desktop { .. })
}

/// Another source, which starts beside the one before.
pub(super) struct Next {
    capture: ScreenCapture,
    /// Until when the one before is kept, which nobody sees any more. `None`
    /// while the desktop asks the user what to share: it goes on until they
    /// picked, and also when they do not.
    pub(super) until: Option<Instant>,
}

/// This computer's shared screen, over calls and rooms.
pub(super) struct LocalScreen {
    screens: Arc<dyn Screens>,
    pub(super) capture: Option<ScreenCapture>,
    /// What the capture is of, as the user asked for it.
    shares: Option<ScreenShare>,
    pub(super) next: Option<Next>,
    /// The next one did not work, and this one goes on; or, when it says so,
    /// the user picked no next one.
    pub(super) kept: Option<(ScreenShare, bool)>,
    /// The graphics card makes no video of this share after all.
    no_video: bool,
    changed: Arc<Notify>,
    /// The user's own tile, while a screen is shared.
    pub(super) own: Option<TrackFrames>,
    /// When black goes out again: only while the capture gives nothing yet
    /// and the call still shows the source before it.
    pub(super) black: Option<Instant>,
}

impl LocalScreen {
    /// How many pictures the capture gave so far.
    pub(super) fn given(&self) -> Option<u64> {
        self.capture.as_ref().map(ScreenCapture::given)
    }

    pub(super) fn new(screens: Arc<dyn Screens>) -> Self {
        Self {
            screens,
            capture: None,
            shares: None,
            next: None,
            kept: None,
            no_video: false,
            changed: Arc::default(),
            own: None,
            black: None,
        }
    }

    /// Waits until the capture does something else.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Whether the graphics card can be asked for video of `share`.
    pub(super) fn makes_video(&mut self, share: Option<&ScreenShare>) -> bool {
        let next = self.next.as_ref().map(|next| &next.capture);
        self.no_video |= next
            .into_iter()
            .chain(&self.capture)
            .any(|c| c.state() == CaptureState::Ended(ScreenProblem::NoEncoder));
        let asked = share.is_some_and(asked);
        !self.no_video && self.screens.makes_video() && (!asked || self.video_goes_on(share))
    }

    /// Video of the source before goes out until the user picked another one
    /// in the system's own dialog.
    fn video_goes_on(&self, share: Option<&ScreenShare>) -> bool {
        let video = |c: &ScreenCapture| {
            c.output() == Some(Output::Video) && matches!(c.state(), CaptureState::Running(_))
        };
        let source = |s: &ScreenShare| s.source;
        self.capture.as_ref().is_some_and(video)
            && self.shares.as_ref().map(source) != share.map(source)
            && self.next.as_ref().is_none_or(|next| next.until.is_none())
    }

    /// Captures what `share` names, slowly when it `rests`, as pictures or
    /// video. How that goes; `None` without a share.
    pub(super) fn run(
        &mut self,
        share: Option<&ScreenShare>,
        output: Output,
        rests: bool,
        now: Instant,
    ) -> Option<CaptureState> {
        let Some(share) = share else {
            self.stop();
            return None;
        };
        let output = if asked(share) {
            Output::Pictures
        } else {
            output
        };
        let (screens, changed) = (Arc::clone(&self.screens), &self.changed);
        let start = || ScreenCapture::start(&*screens, share, output, rests, changed.clone());
        self.next
            .take_if(|next| !next.capture.follow(share, output, rests));
        if self.next.is_none()
            && let Some(before) = &mut self.capture
            && !before.follow(share, output, rests)
        {
            let another = self.shares.is_some_and(|s| s.source != share.source);
            if another && matches!(before.state(), CaptureState::Running(_)) {
                self.next = Some(Next {
                    capture: start(),
                    until: None,
                });
            } else {
                self.capture = None;
            }
        }
        if let Some(mut next) = self.next.take() {
            next.capture.look(now);
            if next.until.is_none() && !next.capture.asks() {
                next.until = Some(now + KEEP_FOR);
            }
            let hidden = next.until.is_some();
            if let Some(before) = &mut self.capture {
                // The one before goes on as it is wanted now.
                before.reshape(share, rests || hidden);
                if hidden {
                    before.hide();
                }
            }
            let before = self.capture.as_mut();
            match before.filter(|c| !matches!(c.state(), CaptureState::Ended(_))) {
                Some(before)
                    if next.capture.state() == CaptureState::Starting
                        && next.until.is_none_or(|until| until > now) =>
                {
                    before.look(now);
                    let before = before.state();
                    self.next = Some(next);
                    return Some(if hidden {
                        CaptureState::Starting
                    } else {
                        before
                    });
                }
                Some(before) if let CaptureState::Ended(why) = next.capture.state() => {
                    tracing::info!(target: "owncord_voice", ?why, "the share before goes on");
                    self.no_video |= why == ScreenProblem::NoEncoder;
                    // One the system's dialog gave goes on under the new name.
                    let declined = why == ScreenProblem::Declined;
                    match self.shares.filter(|s| !(declined && asked(s))) {
                        Some(kept) => {
                            before.reshape(&kept, rests);
                            self.kept = Some((kept, declined));
                            return Some(before.state());
                        }
                        // The user wants no other one after all.
                        None => before.stay_for(&next.capture),
                    }
                }
                _ => self.capture = Some(next.capture),
            }
        }
        self.shares = Some(*share);
        let capture = self.capture.get_or_insert_with(start);
        capture.look(now);
        Some(capture.state())
    }

    /// The capture whose pictures go out, or black until it has one.
    pub(super) fn shown(&self) -> Option<&ScreenCapture> {
        let next = self.next.as_ref().filter(|next| next.until.is_some());
        next.map(|next| &next.capture).or(self.capture.as_ref())
    }

    pub(super) fn shown_mut(&mut self) -> Option<&mut ScreenCapture> {
        let next = self.next.as_mut().filter(|next| next.until.is_some());
        next.map(|next| &mut next.capture).or(self.capture.as_mut())
    }

    /// What the video that goes out is held back by.
    pub(super) fn held(&self) -> Option<Held> {
        self.shown().and_then(ScreenCapture::held)
    }

    /// The call lost pictures.
    pub(super) fn broken(&self) {
        if let Some(capture) = self.shown() {
            capture.broken();
        }
    }

    /// The source gave a picture: before that its sound waits too.
    pub(super) fn shows(&self) -> bool {
        let shows = |c: &ScreenCapture| matches!(c.state(), CaptureState::Running(_));
        self.shown().is_some_and(shows)
    }

    /// When the source counts as one that shows nothing.
    pub(super) fn dark_at(&self) -> Option<Instant> {
        self.shown().and_then(ScreenCapture::dark_at)
    }

    /// Captures nothing any more.
    pub(super) fn stop(&mut self) {
        (self.capture, self.shares) = (None, None);
        (self.next, self.black, self.no_video) = (None, None, false);
    }

    /// The next source may give nothing for a while, as a minimised window
    /// does: until then nobody sees more of the one before, sent in `size`.
    /// The encoder drops a picture that comes too soon after another, so one
    /// black picture is not enough. There is no ready-made black: such a
    /// publication is to go when nothing comes soon (`true`).
    pub(super) fn cover(&mut self, sent: Option<(PictureSize, Maker)>, now: Instant) -> bool {
        let waiting = |c: &&ScreenCapture| c.state() == CaptureState::Starting;
        let due = self.black.is_none_or(|at| at <= now);
        let mut goes = false;
        self.black = match (self.shown().filter(waiting), sent) {
            (Some(_), Some(_)) if !due => self.black,
            (Some(_), Some((_, Maker::Ready))) if self.black.is_some() => {
                goes = true;
                None
            }
            (Some(capture), Some((size, _))) => {
                capture.blank(size);
                Some(now + BLACK_EVERY)
            }
            _ => None,
        };
        goes
    }

    /// The call gets no pictures from now on.
    pub(super) fn stop_sending(&self) {
        if let Some(capture) = self.shown() {
            capture.send_to(None);
        }
    }
}
