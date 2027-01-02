//! The screen or window this client shares in the call: captured while it is
//! shared, sent while a room takes it.
//!
//! [`EngineTask::share_screen`] runs after everything the engine does, as
//! [`EngineTask::camera`] does, and brings the capture, its publication, the
//! user's own tile and what the client is told in line. Nothing else starts
//! or stops them.

use std::sync::Arc;
use std::time::Duration;

use owncord_voice_api::{
    PictureSize, ScreenShare, ScreenShareProblem, ScreenShareState, ScreenSource, ShareQuality,
    SharedSound, VideoFormat, VoiceError, VoiceOutputKind,
};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::super::video::Own;
use super::super::video_format::FormatPick;
use super::publish_video::{CallVideo, budget, budgeted};
use super::{Call, EngineTask};
use crate::room::{Copies, VideoSpec};
use crate::screen::{CaptureState, ScreenCapture, ScreenProblem, Screens, bitrate, problem, rate};
use crate::video::TrackFrames;

/// How often black goes out in place of the source before.
const BLACK_EVERY: Duration = Duration::from_millis(500);

/// A share that nobody watches for so long rests. After a lost connection the
/// server names only the watchers whose own socket is there, and keeps the
/// others in the call for 15 s: by now each has said it anew, or left.
const REST_AFTER: Duration = Duration::from_secs(20);

/// How long the source before comes back when another one does not work.
/// Later nobody expects it on the air any more. Longer than a desktop's own
/// capture waits for its first picture.
const KEEP_FOR: Duration = Duration::from_secs(8);

/// Another source, which starts beside the one before.
struct Next {
    capture: ScreenCapture,
    /// Until when the one before is kept, which nobody sees any more. `None`
    /// while the desktop asks the user what to share: it goes on until they
    /// picked, and also when they do not.
    until: Option<Instant>,
}

/// This computer's shared screen, over calls and rooms.
pub(super) struct LocalScreen {
    screens: Arc<dyn Screens>,
    capture: Option<ScreenCapture>,
    /// What the capture is of, as the user asked for it.
    shares: Option<ScreenShare>,
    next: Option<Next>,
    /// The next one did not work, and this one goes on; or, when it says so,
    /// the user picked no next one.
    kept: Option<(ScreenShare, bool)>,
    changed: Arc<Notify>,
    /// The user's own tile, while a screen is shared.
    own: Option<TrackFrames>,
    /// When black goes out again: only while the capture gives nothing yet
    /// and the call still shows the source before it.
    black: Option<Instant>,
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
            changed: Arc::default(),
            own: None,
            black: None,
        }
    }

    /// Waits until the capture does something else.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Captures what `share` names, slowly when it `rests`. How that goes;
    /// `None` without a share.
    fn run(
        &mut self,
        share: Option<&ScreenShare>,
        rests: bool,
        now: Instant,
    ) -> Option<CaptureState> {
        let Some(share) = share else {
            self.stop();
            return None;
        };
        let (screens, changed) = (Arc::clone(&self.screens), &self.changed);
        let start = || ScreenCapture::start(&*screens, share, rests, changed.clone());
        self.next.take_if(|next| !next.capture.follow(share, rests));
        if self.next.is_none()
            && let Some(before) = &mut self.capture
            && !before.follow(share, rests)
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
                    // One the system's dialog gave goes on under the new name.
                    let declined = why == ScreenProblem::Declined;
                    let asked = |s: &ScreenShare| matches!(s.source, ScreenSource::Desktop { .. });
                    match self.shares.filter(|s| !(declined && asked(s))) {
                        Some(kept) => {
                            before.follow(&kept, rests);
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
    fn shown(&self) -> Option<&ScreenCapture> {
        let next = self.next.as_ref().filter(|next| next.until.is_some());
        next.map(|next| &next.capture).or(self.capture.as_ref())
    }

    /// The source gave a picture: before that its sound waits too.
    pub(super) fn shows(&self) -> bool {
        let shows = |c: &ScreenCapture| matches!(c.state(), CaptureState::Running(_));
        self.shown().is_some_and(shows)
    }

    /// When the source counts as one that shows nothing.
    fn dark_at(&self) -> Option<Instant> {
        self.shown().and_then(ScreenCapture::dark_at)
    }

    /// Captures nothing any more.
    pub(super) fn stop(&mut self) {
        (self.capture, self.shares) = (None, None);
        (self.next, self.black) = (None, None);
    }

    /// The next source may give nothing for a while, as a minimised window
    /// does: until then nobody sees more of the one before, sent in `size`.
    /// The encoder drops a picture that comes too soon after another, so one
    /// black picture is not enough.
    fn cover(&mut self, sent: Option<PictureSize>, now: Instant) {
        let waiting = |c: &&ScreenCapture| c.state() == CaptureState::Starting;
        self.black = match (self.shown().filter(waiting), sent) {
            (Some(_), Some(_)) if self.black.is_some_and(|at| at > now) => self.black,
            (Some(capture), Some(size)) => {
                capture.blank(size);
                Some(now + BLACK_EVERY)
            }
            _ => None,
        };
    }

    /// The call gets no pictures from now on.
    pub(super) fn stop_sending(&self) {
        if let Some(capture) = self.shown() {
            capture.send_to(None);
        }
    }
}

/// The shared screen in one call, over its rooms.
#[derive(Default)]
pub(super) struct CallScreen {
    pub(super) share: Option<ScreenShare>,
    pick: FormatPick,
    /// The format was picked in the last step: only then can a planned
    /// change of it be made.
    picking: bool,
    /// The state last told.
    told: ScreenShareState,
    /// Since when nobody watches; `None` while somebody does.
    unwatched: Option<Instant>,
}

impl CallScreen {
    pub(super) fn on(&self) -> bool {
        self.share.is_some()
    }

    pub(super) fn unwatched(&self) -> bool {
        self.unwatched.is_some()
    }

    /// When it rests, unless somebody watches before.
    fn rests_at(&self) -> Option<Instant> {
        self.unwatched.map(|since| since + REST_AFTER)
    }

    /// What to publish `share` with, in at most `budget`.
    fn spec(
        &mut self,
        video: &CallVideo,
        budget: u64,
        chosen: Option<VideoFormat>,
        (share, size): (&ScreenShare, PictureSize),
        now: Instant,
    ) -> VideoSpec {
        let (format, hardware) = video.format(&mut self.pick, chosen, now);
        let room = !matches!(share.quality, ShareQuality::Low | ShareQuality::Source)
            && VideoSpec::share_copy_fits(budget);
        let copies = match (share.copy, room) {
            (false, _) => Copies::Off,
            (true, false) => Copies::NoRoom,
            (true, true) => Copies::On,
        };
        VideoSpec {
            screen: Some(share.mode),
            test: share.test,
            format,
            hardware,
            size,
            fps: rate(share),
            bitrate: budgeted(bitrate(share), budget),
            copies,
        }
    }
}

impl Call {
    /// When a planned change of the shared screen's format is due.
    pub(super) fn screen_deadline(&self) -> Option<Instant> {
        self.screen.pick.deadline().filter(|_| self.screen.picking)
    }
}

impl EngineTask {
    /// Shares `share` in the current call, or nothing.
    pub(super) fn set_screen(&mut self, share: Option<ScreenShare>) {
        if let Some(call) = self.call.as_mut() {
            if call.screen.share.is_none() && call.screen.unwatched.is_some() {
                // People need a moment to open one that just began.
                call.screen.unwatched = Some(Instant::now());
            }
            call.screen.share = share;
            // The user asks again.
            call.forget_tries(Own::Screen);
        }
    }

    /// Somebody watches the current call's shared screen from now on, or
    /// nobody does.
    pub(super) fn screen_watched(&mut self, watched: bool) {
        if let Some(call) = self.call.as_mut() {
            let since = call.screen.unwatched.unwrap_or_else(Instant::now);
            call.screen.unwatched = (!watched).then_some(since);
        }
    }

    /// When the capture is to be looked at, or covered, or rests.
    pub(super) fn screen_look(&self) -> Option<Instant> {
        let look = self.screen.capture.as_ref().map(ScreenCapture::deadline)?;
        let now = Instant::now();
        let rests = self.call.as_ref().and_then(|c| c.screen.rests_at());
        let rests = rests.filter(|at| *at > now);
        let dark = self.screen.dark_at().filter(|at| *at > now);
        let kept = self.screen.next.as_ref().and_then(|next| next.until);
        [Some(look), self.screen.black, rests, dark, kept]
            .into_iter()
            .flatten()
            .min()
    }

    /// Brings the shared screen in line with what is wanted of it now.
    pub(super) async fn share_screen(&mut self) {
        let told = self.screen_step();
        if let Some(owner) = self.call.as_ref().map(|c| c.owner) {
            for kind in told {
                self.emit(owner, kind).await;
            }
        }
    }

    fn screen_step(&mut self) -> Vec<VoiceOutputKind> {
        let now = Instant::now();
        let mut out = Vec::new();
        let call = self.call.as_ref();
        let share = call.and_then(|c| c.screen.share);
        let allowed = share.filter(|_| call.is_some_and(|c| c.rights.screen));
        let rests = call.is_some_and(|c| c.screen.rests_at().is_some_and(|at| at <= now));
        // The user's own tile goes on as before while it shows.
        let unseen = rests
            && !call.is_some_and(|c| {
                let (session, me) = (c.owner.session_id, c.video.me);
                self.video.own_wanted(session, me, Own::Screen)
            });
        let mut capture = self.screen.run(allowed.as_ref(), unseen, now);
        if let Some(capture) = self.screen.shown() {
            capture.rest(rests);
        }
        if let Some(call) = self.call.as_mut() {
            if let Some((kept, declined)) = self.screen.kept.take()
                && let Some(picked) = call.screen.share.replace(kept)
            {
                let (picked, kept) = (picked.source, kept.source);
                let error = VoiceError::ScreenShareKept {
                    picked,
                    kept,
                    declined,
                };
                out.push(VoiceOutputKind::Error(error));
            }
            let failed = match capture {
                None if share.is_some() => Some(ScreenShareProblem::NotAllowed),
                None => None,
                Some(CaptureState::Ended(why)) => Some(match problem(why) {
                    ScreenShareProblem::Failed | ScreenShareProblem::Unsupported
                        if call.screen.told == ScreenShareState::On =>
                    {
                        ScreenShareProblem::Stopped
                    }
                    why => why,
                }),
                Some(_) if call.gave_up_sending(Own::Screen) => Some(ScreenShareProblem::NotSent),
                Some(_) => None,
            };
            if let Some(why) = failed {
                tracing::info!(target: "owncord_voice", ?why, "the shared screen stopped");
                call.screen.share = None;
                call.forget_tries(Own::Screen);
                capture = self.screen.run(None, false, now);
                out.push(VoiceOutputKind::Error(VoiceError::ScreenShare(why)));
                // Nor is it heard.
                self.share_sound(SharedSound::Stream, None);
            }
        }

        self.publish_screen(capture, now);
        self.show_screen(now);

        let dark = self.screen.dark_at().is_some_and(|at| at <= now);
        if let Some(call) = self.call.as_mut() {
            let state = match (&call.screen.share, call.own_video(Own::Screen)) {
                (None, _) => ScreenShareState::Off,
                _ if dark => ScreenShareState::NoPicture,
                (Some(_), Some(_)) => ScreenShareState::On,
                (Some(_), None) => ScreenShareState::Starting,
            };
            if state != call.screen.told {
                call.screen.told = state;
                out.push(VoiceOutputKind::ScreenShare(state));
            }
        }
        out
    }

    fn publish_screen(&mut self, capture: Option<CaptureState>, now: Instant) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let share = call.screen.share;
        if share.is_none() {
            call.screen.pick = FormatPick::default();
        }
        let budget = budget(call.video.rules.cap, Own::Screen, call.camera.on);
        // Nothing while a capture starts: what is published stays, for the
        // pictures of another window.
        let spec = match (capture, &share) {
            (Some(CaptureState::Running(size)), Some(share)) => {
                let format = self.camera.settings.format;
                let spec = call
                    .screen
                    .spec(&call.video, budget, format, (share, size), now);
                Some(spec)
            }
            _ => None,
        };
        call.screen.picking = spec.is_some();
        self.publish_video(Own::Screen, share.is_some(), spec, now);
    }

    /// The pictures go to the publication and the user's own tile.
    fn show_screen(&mut self, now: Instant) {
        let call = self.call.as_ref().filter(|c| c.screen.on());
        let video = &mut self.video;
        match call {
            Some(call) => {
                let (session, me) = (call.owner.session_id, call.video.me);
                self.screen
                    .own
                    .get_or_insert_with(|| video.own(session, me, Own::Screen));
            }
            None if self.screen.own.take().is_some() => video.no_own(Own::Screen),
            None => {}
        }
        if let Some(capture) = self.screen.shown() {
            capture.send_to(call.and_then(|c| c.own_video(Own::Screen)));
            capture.show_on(self.screen.own.iter().cloned().collect());
        }
        let sent = call.and_then(|c| c.own_video_spec(Own::Screen).map(|s| s.size));
        self.screen.cover(sent, now);
    }
}
