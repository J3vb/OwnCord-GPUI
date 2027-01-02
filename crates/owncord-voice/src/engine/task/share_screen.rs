//! The screen or window this client shares in the call: captured while it is
//! shared, sent while a room takes it.
//!
//! [`EngineTask::share_screen`] runs after everything the engine does, as
//! [`EngineTask::camera`] does, and brings the capture, its publication, the
//! user's own tile and what the client is told in line. Nothing else starts
//! or stops them.

use std::time::Duration;

use owncord_voice_api::{
    PictureSize, ScreenShare, ScreenShareProblem, ScreenShareState, ShareQuality, SharedSound,
    VideoFormat, VoiceError, VoiceOutputKind,
};
use tokio::time::Instant;

use super::super::video::Own;
use super::super::video_format::FormatPick;
use super::publish_video::{budget, budgeted};
use super::{Call, EngineTask};
use crate::room::{Copies, Maker, VideoSpec};
use crate::screen::{CaptureState, Output, ScreenCapture, bitrate, problem, rate};

/// A share that nobody watches for so long rests. After a lost connection the
/// server names only the watchers whose own socket is there, and keeps the
/// others in the call for 15 s: by now each has said it anew, or left.
const REST_AFTER: Duration = Duration::from_secs(20);

/// The shared screen in one call, over its rooms.
#[derive(Default)]
pub(super) struct CallScreen {
    pub(super) share: Option<ScreenShare>,
    pick: FormatPick,
    /// What it is sent in and who makes that, as picked in the last step:
    /// only then can a planned change of it be made.
    way: Option<(VideoFormat, Maker)>,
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
        share: &ScreenShare,
        (format, maker): (VideoFormat, Maker),
        size: PictureSize,
        budget: u64,
    ) -> VideoSpec {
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
            maker,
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
        self.screen
            .pick
            .deadline()
            .filter(|_| self.screen.way.is_some())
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
        let mut output = self.pick_way(allowed.as_ref(), now);
        let mut capture = self.screen.run(allowed.as_ref(), output, unseen, now);
        if output == Output::Video && !self.screen.makes_video(None) {
            // The graphics card said so just now.
            self.screen.kept = None;
            output = self.pick_way(allowed.as_ref(), now);
            capture = self.screen.run(allowed.as_ref(), output, unseen, now);
        }
        if let Some(capture) = self.screen.shown_mut() {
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
                capture = self.screen.run(None, output, false, now);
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

    /// Picks what `share` is sent in and who makes that; what the capture is
    /// to give for it.
    fn pick_way(&mut self, share: Option<&ScreenShare>, now: Instant) -> Output {
        let video = self.screen.makes_video(share);
        let Some(call) = self.call.as_mut() else {
            return Output::Pictures;
        };
        let Some(share) = share else {
            (call.screen.pick, call.screen.way) = (FormatPick::default(), None);
            return Output::Pictures;
        };
        // A copy beside it is one more picture to encode, which libwebrtc
        // does only for its own encoders. Only those know the test modes too.
        let ready = video && !share.copy && share.test.is_none();
        let chosen = self.camera.settings.format;
        let way = call.video.format(&mut call.screen.pick, chosen, ready, now);
        call.screen.way = Some(way);
        match way {
            (_, Maker::Ready) => Output::Video,
            _ => Output::Pictures,
        }
    }

    fn publish_screen(&mut self, capture: Option<CaptureState>, now: Instant) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let budget = budget(call.video.rules.cap, Own::Screen, call.camera.on);
        let share = call.screen.share;
        let wanted = share.zip(call.screen.way);
        if let (Some((share, _)), Some(capture)) = (&wanted, self.screen.shown_mut()) {
            capture.allow(budgeted(bitrate(share), budget));
        }
        // Nothing while a capture starts: what is published stays, for the
        // pictures of another window. Only when somebody else makes the
        // video from now on it is of no use any more.
        let spec = match (capture, &wanted) {
            (Some(CaptureState::Running(size)), Some((share, way))) => {
                Some(CallScreen::spec(share, *way, size, budget))
            }
            _ => None,
        };
        let maker = call.own_video_spec(Own::Screen).map(|spec| spec.maker);
        let of_use = !wanted.is_some_and(|(_, way)| maker.is_some_and(|maker| maker != way.1));
        self.publish_video(Own::Screen, share.is_some() && of_use, spec, now);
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
        let seen = call.is_some_and(|c| {
            let (session, me) = (c.owner.session_id, c.video.me);
            self.video.own_wanted(session, me, Own::Screen)
        });
        let own = self.screen.own.iter().cloned().collect();
        if let Some(capture) = self.screen.shown_mut() {
            capture.send_to(call.and_then(|c| c.own_video(Own::Screen)));
            capture.show_on(own);
            capture.preview(seen);
        }
        let sent = call.and_then(|c| c.own_video_spec(Own::Screen));
        let sent = sent.map(|spec| (spec.size, spec.maker));
        if self.screen.cover(sent, now) {
            self.publish_video(Own::Screen, false, None, now);
        }
    }
}
