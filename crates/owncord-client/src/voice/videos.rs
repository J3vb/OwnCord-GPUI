//! The user's own camera and shared screen in the held call, between the
//! engine and the server.
//!
//! Each is on in the engine first and then told to the server
//! (`voice_camera`, `voice_screenshare`), so the server never shows one that
//! is not sent. A refusal turns it off again. A call lost with the
//! connection goes on with both when it is joined again; one that is joined
//! with video starts with the camera, and every other with neither. The sound of
//! a shared screen comes and goes with it.

use owncord_core::{OwnVideo, VoiceFrame, new_request_id};
use owncord_proto::{ChannelId, RequestId, SessionId, WsErrorCode};
use owncord_voice_api::{
    CameraState, ScreenShare, ScreenShareProblem, ScreenShareState, ScreenSource, SharedSound,
    SoundTarget, VideoRules, VoiceDirective, VoiceOwner,
};
use tokio::time::Instant;

use super::{SELF_FRAME_WINDOW, SelfBudget, State, VoiceNotice, VoiceOrchestrator};

/// How often the server is asked to turn a video off, when it cannot.
const OFF_TRIES: u8 = 3;

/// One of the videos, as the server was told of it.
#[derive(Debug, Default)]
pub(super) struct ToldVideo {
    /// What it has by the last frame queued; `None` where its row is the
    /// better guess.
    on: Option<bool>,
    budget: SelfBudget,
    /// The last frame queued for the held call: a refusal of an older one
    /// says nothing any more.
    frame: Option<(RequestId, bool)>,
    /// How often in a row the server could not turn it off.
    off_tries: u8,
}

/// The screen this user shares.
#[derive(Debug)]
struct Shared {
    screen: ScreenShare,
    sound: Option<SoundTarget>,
    /// It ended by itself: a lost call goes on without it. One picked just
    /// then runs after that was said, so this may be taken back.
    ended: bool,
    /// It goes on with a call that was lost, and nobody can see it yet.
    returning: bool,
}

/// The user's own videos.
#[derive(Debug, Default)]
pub(super) struct OwnVideos {
    camera: ToldVideo,
    screen: ToldVideo,
    share: Option<Shared>,
    /// What was shared before it without a break, by source: the engine goes
    /// back to one of them when the next does not work.
    earlier: Vec<Shared>,
    /// The camera goes on with the call being joined: it was on in it before
    /// the connection was lost, or the user joins with video.
    pub(super) camera_back: bool,
    /// The user turned the camera off in the held call; the engine may not
    /// have said yet that it is.
    pub(super) camera_off: bool,
    /// A lost call is joined again.
    pub(super) back: bool,
    /// The engine was told that nobody watches in the held call.
    unwatched: bool,
}

const BOTH: [OwnVideo; 2] = [OwnVideo::Camera, OwnVideo::Screen];

impl OwnVideos {
    fn of(&mut self, video: OwnVideo) -> &mut ToldVideo {
        match video {
            OwnVideo::Camera => &mut self.camera,
            OwnVideo::Screen => &mut self.screen,
        }
    }

    /// The held call was lost with the connection, and is joined again.
    /// `camera`: it was on.
    pub(super) fn lost(&mut self, camera: bool) {
        self.back = true;
        self.camera_back = camera;
    }

    /// A join is sent; `lost`: for a call that was lost.
    pub(super) fn joining(&mut self, lost: bool) {
        self.back &= lost;
        self.camera_back &= lost;
    }

    /// A screen is shared, or once the lost call is back.
    pub(super) fn shares(&self) -> bool {
        self.share.as_ref().is_some_and(|s| !s.ended)
    }

    /// Shares `next` in place of what is shared now.
    fn replace(&mut self, next: Option<Shared>) {
        let before = self.share.take().filter(|s| !s.ended && next.is_some());
        match before {
            Some(before) => {
                let source = before.screen.source;
                self.earlier.retain(|s| s.screen.source != source);
                self.earlier.push(before);
            }
            None => self.earlier.clear(),
        }
        self.share = next;
    }

    /// Another call is held: the server knows nothing of it.
    pub(super) fn another_call(&mut self) {
        (self.unwatched, self.camera_off) = (false, false);
        for video in BOTH {
            let told = self.of(video);
            (told.on, told.frame, told.off_tries) = (None, None, 0);
        }
    }

    /// The server's row for the user is the newest there is.
    pub(super) fn trust_row(&mut self) {
        for video in BOTH {
            self.of(video).on = None;
        }
    }
}

impl VoiceOrchestrator {
    /// Turns the camera on or off in the held call; without one it does
    /// nothing. While a lost call is joined again, or one with video, it
    /// counts for then. How it goes is in [`super::CallMedia::camera`], and a
    /// problem comes as a [`VoiceNotice`].
    pub fn set_camera(&self, on: bool) {
        let mut st = self.lock();
        if let Some(owner) = st.held {
            self.submit(&mut st, VoiceDirective::SetCamera { owner, on });
            st.videos.camera_off = !on;
            // A call with video that is being joined starts without it too.
            st.videos.camera_back &= on;
        } else if st.videos.back || st.videos.camera_back {
            st.videos.camera_back = on;
        }
        self.release(st);
    }

    /// Whether the user joined the call of `channel` with the camera `on`. It
    /// goes on once a call that is being joined is there, or at once in the
    /// one that is held; that one keeps a camera that is on. For another call
    /// it does nothing, and another join takes it back.
    pub fn camera_in(&self, session: SessionId, channel: ChannelId, on: bool) {
        let mut st = self.lock();
        let joining = (st.sessions.get(&session))
            .and_then(|s| s.outstanding)
            .is_some_and(|o| o.channel == channel);
        let held = (st.held).filter(|o| o.session_id == session && o.channel == channel);
        if joining {
            st.videos.camera_back = on;
        } else if let Some(owner) = held.filter(|_| on) {
            st.videos.camera_off = false;
            self.submit(&mut st, VoiceDirective::SetCamera { owner, on: true });
        }
        self.release(st);
    }

    /// Shares a screen or window in the held call, with this sound or
    /// without; changes how it is shared; or stops it with `None`. Without a
    /// call it does nothing. While a lost call is joined again it counts for
    /// when that is back. How it goes is in [`super::CallMedia::screen`],
    /// and a problem comes as a [`VoiceNotice`].
    pub fn share_screen(&self, share: Option<(ScreenShare, Option<SoundTarget>)>) {
        let mut st = self.lock();
        if st.held.is_some() || st.videos.back {
            let screen = share.as_ref().map(|(screen, _)| *screen);
            let sound = share.as_ref().and_then(|(_, sound)| sound.clone());
            st.videos.replace(share.map(|(screen, sound)| Shared {
                screen,
                sound,
                ended: false,
                returning: false,
            }));
            st.media.share_kept = None;
            if let Some(owner) = st.held {
                let share = screen;
                self.submit(&mut st, VoiceDirective::ShareScreen { owner, share });
                self.tell_watched(&mut st, owner);
            }
            self.set_shared(&mut st, SharedSound::Stream, sound);
        }
        self.release(st);
    }

    /// The engine said that the shared screen ended by itself, or runs. Its
    /// sound follows.
    pub(super) fn screen_runs(&self, st: &mut State, runs: bool) {
        let Some(share) = st.videos.share.as_mut().filter(|s| s.ended == runs) else {
            return;
        };
        share.ended = !runs;
        let sound = share.sound.clone().filter(|_| runs);
        self.set_shared(st, SharedSound::Stream, sound);
    }

    /// The engine said that the shared screen ended for `problem`: what the
    /// user has to know of that.
    pub(super) fn screen_ended(&self, st: &mut State, problem: ScreenShareProblem) {
        self.screen_runs(st, false);
        let share = st.videos.share.as_mut();
        let returning = share.is_some_and(|s| std::mem::take(&mut s.returning));
        self.notify_user(match problem {
            // The user knows what they pressed.
            ScreenShareProblem::Declined => return,
            // Sharing again would not work either.
            ScreenShareProblem::NotAllowed => VoiceNotice::ScreenShare(problem),
            _ if returning => VoiceNotice::ScreenShareLost,
            _ => VoiceNotice::ScreenShare(problem),
        });
    }

    /// The engine said how far the shared screen is.
    pub(super) fn screen_is(&self, st: &mut State, state: ScreenShareState) {
        if state != ScreenShareState::Off {
            self.screen_runs(st, true);
        }
        if state == ScreenShareState::On {
            // The one before may be the one that is seen, and go on.
            let videos = &mut st.videos;
            for share in videos.share.iter_mut().chain(&mut videos.earlier) {
                share.returning = false;
            }
        }
    }

    /// What the server of `session` says of the video in its calls, for the
    /// call that is held there and the next ones.
    pub(super) fn set_video_rules(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        rules: VideoRules,
    ) {
        if let Some(s) = st.sessions.get_mut(&session) {
            s.video_rules = rules;
        }
        if let Some(owner) = held_here {
            self.submit(st, VoiceDirective::SetVideoRules { owner, rules });
        }
    }

    /// The engine goes on with the source `kept`, as nothing came of the one
    /// `picked` in its place. Its sound follows. False when the user picked
    /// something else meanwhile.
    pub(super) fn share_kept(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        picked: ScreenSource,
        kept: ScreenSource,
    ) -> bool {
        let videos = &mut st.videos;
        if videos.share.as_ref().map(|s| s.screen.source) != Some(picked) {
            return false;
        }
        let Some(at) = videos.earlier.iter().position(|s| s.screen.source == kept) else {
            return false;
        };
        let share = videos.earlier.remove(at);
        let sound = share.sound.clone();
        videos.share = Some(share);
        self.set_shared(st, SharedSound::Stream, sound);
        Self::media_of(st, owner).share_kept = Some((picked, kept));
        true
    }

    /// A new call starts: with the videos of the one before when that was
    /// lost, or none.
    pub(super) fn start_videos(&self, st: &mut State, owner: VoiceOwner) {
        if std::mem::take(&mut st.videos.camera_back) {
            self.submit(st, VoiceDirective::SetCamera { owner, on: true });
        }
        let back = std::mem::take(&mut st.videos.back);
        st.videos.share.take_if(|s| !back || s.ended);
        if let Some(share) = &mut st.videos.share {
            share.returning = true;
            let share = Some(share.screen);
            self.submit(st, VoiceDirective::ShareScreen { owner, share });
            self.tell_watched(st, owner);
        }
    }

    /// Tells the engine whether somebody watches the screen shared in
    /// `owner`'s call, when that changed.
    pub(super) fn tell_watched(&self, st: &mut State, owner: VoiceOwner) {
        let watched = st.sessions.get(&owner.session_id).is_none_or(|s| {
            s.me.is_none_or(|me| s.watching.iter().any(|w| w.user_ids.contains(&me)))
        });
        if st.videos.share.is_some() && st.videos.unwatched == watched {
            st.videos.unwatched = !watched;
            self.submit(st, VoiceDirective::ScreenWatched { owner, watched });
        }
    }

    /// Tells the server which of the videos the engine sends, where that
    /// differs from what it has; one that is starting changes nothing. When
    /// a frame over its budget may go.
    pub(super) fn sync_videos(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        now: Instant,
    ) -> Option<Instant> {
        let row = st.own_row.unwrap_or_default();
        let known = st.media_owner == Some(owner);
        let camera = match st.media.camera {
            _ if !known => Some(false),
            CameraState::On => Some(true),
            CameraState::Off => Some(false),
            CameraState::Starting => None,
        };
        let screen = match st.media.screen {
            _ if !known => Some(false),
            ScreenShareState::On => Some(true),
            ScreenShareState::Off => Some(false),
            _ => None,
        };
        let mut due: Option<Instant> = None;
        for (video, sent, has) in [
            (OwnVideo::Camera, camera, row.camera),
            (OwnVideo::Screen, screen, row.screen),
        ] {
            let told = st.videos.of(video);
            let Some(enabled) = sent.filter(|on| told.on.unwrap_or(has) != *on) else {
                continue;
            };
            if let Err(at) = told.budget.check(now) {
                due = Some(due.map_or(at, |d| d.min(at)));
                continue;
            }
            let request = new_request_id();
            let frame = VoiceFrame::Video {
                video,
                request,
                enabled,
            };
            if self.send_self_frame(st, owner, frame) {
                let told = st.videos.of(video);
                if enabled {
                    told.off_tries = 0;
                }
                told.on = Some(enabled);
                told.frame = Some((request, enabled));
                told.budget.spend(now);
            }
        }
        due
    }

    /// The server refused the frame `request` about `video`: it goes off
    /// again when it was to be on. Over the rate limit the frame goes again;
    /// one that turns the video off does so a few times.
    pub(super) fn video_refused(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        video: OwnVideo,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) {
        let told = st.videos.of(video);
        let Some((_, enabled)) = told.frame.take_if(|(r, _)| *r == request) else {
            return;
        };
        let limited = code == Some(WsErrorCode::RateLimited);
        if !enabled && !limited {
            told.off_tries = told.off_tries.saturating_add(1);
            if told.off_tries >= OFF_TRIES {
                // Nothing to turn off, as far as the server is concerned.
                return;
            }
        }
        if !enabled || limited {
            // The row still has what it had before the frame.
            told.on = Some(!enabled);
            let retry = Instant::now() + SELF_FRAME_WINDOW;
            st.self_due = Some(st.self_due.map_or(retry, |at| at.min(retry)));
            return;
        }
        told.on = Some(false);
        let (session, channel) = (owner.session_id, owner.channel);
        self.notify_user(match video {
            OwnVideo::Camera => {
                self.submit(st, VoiceDirective::SetCamera { owner, on: false });
                VoiceNotice::CameraRefused {
                    session,
                    channel,
                    code,
                }
            }
            OwnVideo::Screen => {
                st.videos.share = None;
                self.submit(st, VoiceDirective::ShareScreen { owner, share: None });
                self.set_shared(st, SharedSound::Stream, None);
                VoiceNotice::ScreenShareRefused {
                    session,
                    channel,
                    code,
                }
            }
        });
    }
}
