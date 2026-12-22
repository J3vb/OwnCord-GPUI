//! This client's camera: opened while the call or a preview wants it, sent
//! while a room takes it.
//!
//! [`EngineTask::camera`] runs after everything the engine does and brings
//! the parts in line: the capture, its publication, what the screen shows
//! and what the client is told. Nothing else starts or stops them.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_proto::UserId;
use owncord_voice_api::{
    CameraProblem, CameraQuality, CameraState, DeviceId, PictureSize, VideoFormat, VideoSettings,
    VoiceError, VoiceInboundEvent, VoiceOutputKind,
};
use tokio::time::Instant;
use tokio_util::sync::DropGuard;

use super::super::format::{FormatPick, Viewers};
use super::{Call, Done, EngineTask, MAX_PUBLISH_TRIES, Media, retry_delay, sleep_until};
use crate::camera::{Cameras, Capture, CaptureRequest, CaptureState, shape};
use crate::room::{LocalVideo, PublishFailed, VideoSpec};
use crate::video::{Encoders, TrackFrames};

/// The longest the engine's end waits for the camera's thread.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// The longest a camera may take from the user's choice to its first
/// picture, with the time the one before it needs to close. The capture
/// thread has a shorter limit of its own, but not while the system does not
/// answer it.
pub(in crate::engine) const OPEN_LIMIT: Duration = Duration::from_secs(15);

/// This computer's camera, over calls and rooms.
pub(super) struct LocalCamera {
    cameras: Arc<dyn Cameras>,
    pub(super) settings: VideoSettings,
    pub(super) device: Option<DeviceId>,
    capture: Option<Capture>,
    /// When the capture must have given a picture.
    due: Option<Instant>,
    /// The thread of the last capture, which may still hold the camera.
    last: Option<JoinHandle<()>>,
    /// This one ended by itself: not opened again until somebody asks.
    gave_up: Option<(CaptureRequest, CameraProblem)>,
    /// The user's own tile, while the camera is on in a call.
    own: Option<TrackFrames>,
    preview: Option<TrackFrames>,
    /// A capture ended since the preview was started: its last picture must
    /// not stand for the next camera, or for one that stopped.
    stale_preview: bool,
}

impl LocalCamera {
    pub(super) fn new(cameras: Arc<dyn Cameras>) -> Self {
        Self {
            cameras,
            settings: VideoSettings::default(),
            device: None,
            capture: None,
            due: None,
            last: None,
            gave_up: None,
            own: None,
            preview: None,
            stale_preview: false,
        }
    }

    /// Waits until the capture does something else, or should have.
    pub(super) async fn changed(&mut self) {
        let due = self.due;
        let Some(capture) = &mut self.capture else {
            return std::future::pending().await;
        };
        tokio::select! {
            () = capture.changed() => {}
            () = sleep_until(due) => {}
        }
    }

    /// Captures while `wanted`, from the chosen camera in the chosen
    /// quality. How that goes.
    fn run(&mut self, wanted: bool) -> Option<CaptureState> {
        if !wanted {
            self.end();
            self.gave_up = None;
            return None;
        }
        let request = CaptureRequest {
            device: self.device.clone(),
            quality: self.settings.camera,
        };
        self.gave_up.take_if(|(of, _)| *of != request);
        if self.capture.as_ref().is_some_and(|c| c.request != request) {
            self.end();
        }
        let mut state = self.capture.as_ref().map(Capture::state);
        if state != Some(CaptureState::Opening) {
            self.due = None;
        } else if self.due.is_some_and(|due| due <= Instant::now()) {
            tracing::warn!(target: "owncord_voice", "the camera did not open in time");
            state = Some(CaptureState::Ended(CameraProblem::Failed));
        }
        if let Some(CaptureState::Ended(problem)) = state {
            self.end();
            self.gave_up = Some((request.clone(), problem));
        }
        if let Some((_, problem)) = self.gave_up {
            return Some(CaptureState::Ended(problem));
        }
        if self.capture.is_none() {
            self.due = Some(Instant::now() + OPEN_LIMIT);
        }
        let (cameras, last) = (&self.cameras, &mut self.last);
        let capture = self
            .capture
            .get_or_insert_with(|| Capture::start(cameras.clone(), request, last.take()));
        Some(capture.state())
    }

    fn end(&mut self) {
        self.due = None;
        if let Some(capture) = self.capture.take() {
            self.last = capture.end();
            self.stale_preview = true;
        }
    }

    /// Ends the capture and waits for its thread, a while.
    pub(super) async fn close(&mut self) {
        self.end();
        if let Some(thread) = self.last.take() {
            let ended = tokio::task::spawn_blocking(move || thread.join());
            if tokio::time::timeout(CLOSE_WAIT, ended).await.is_err() {
                tracing::warn!(target: "owncord_voice", "the camera did not close in time");
            }
        }
    }
}

/// The camera in one call, over its rooms.
pub(super) struct CallCamera {
    on: bool,
    /// The most the server lets a person send, in bit/s; `0` is no limit.
    pub(super) cap: u64,
    me: UserId,
    viewers: Viewers,
    encoders: Encoders,
    pick: FormatPick,
    /// The format was picked in the last step: only then can a planned
    /// change of it be made.
    picking: bool,
    /// The state last told.
    told: CameraState,
}

impl CallCamera {
    pub(super) fn new(me: UserId, encoders: Encoders) -> Self {
        Self {
            on: false,
            cap: 0,
            me,
            viewers: Viewers::new(me),
            encoders,
            pick: FormatPick::default(),
            picking: false,
            told: CameraState::Off,
        }
    }

    pub(super) fn me(&self) -> UserId {
        self.me
    }

    /// The camera went off by itself.
    fn fail(&mut self, problem: CameraProblem, out: &mut Vec<VoiceOutputKind>) {
        tracing::info!(target: "owncord_voice", ?problem, "the camera went off");
        self.on = false;
        out.push(VoiceOutputKind::Error(VoiceError::Camera(problem)));
    }

    /// What to publish pictures of this `size` with.
    fn spec(&mut self, settings: VideoSettings, size: PictureSize, now: Instant) -> VideoSpec {
        let format = self.format(settings, now);
        let rate = bitrate(settings.camera);
        VideoSpec {
            screen: false,
            format,
            hardware: format == VideoFormat::H264 && self.encoders.h264_hardware,
            size,
            fps: shape(settings.camera).1,
            bitrate: if self.cap == 0 {
                rate
            } else {
                rate.min(self.cap)
            },
            copies: settings.camera != CameraQuality::Source,
        }
    }

    fn format(&mut self, settings: VideoSettings, now: Instant) -> VideoFormat {
        let preferred = preferred(settings.format, self.encoders);
        let shown = self.viewers.show(preferred);
        self.pick.pick(preferred, shown, now)
    }
}

/// The format to send in when everybody shows it. Left to the engine, that
/// is H.264 where the graphics card makes it (on Windows, as the current
/// client), and VP8 elsewhere: in software it costs the least.
fn preferred(chosen: Option<VideoFormat>, encoders: Encoders) -> VideoFormat {
    match chosen {
        Some(format) if encoders.has(format) => format,
        None if cfg!(windows) && encoders.h264_hardware => VideoFormat::H264,
        _ => VideoFormat::Vp8,
    }
}

/// The most a quality is sent with, in bit/s (the current client's
/// `videoPresets.ts`).
fn bitrate(quality: CameraQuality) -> u64 {
    match quality {
        CameraQuality::Low => 600_000,
        CameraQuality::Medium => 1_700_000,
        CameraQuality::High => 4_000_000,
        CameraQuality::Source => 8_000_000,
    }
}

/// The camera in one live room.
#[derive(Default)]
pub(super) struct RoomCamera {
    publication: Publication,
    /// Publishes that failed in a row.
    tries: u32,
}

#[derive(Default)]
enum Publication {
    #[default]
    None,
    /// Being published; dropping the guard gives it up.
    Publishing {
        spec: VideoSpec,
        /// The camera went off meanwhile, or the right to send it: what
        /// comes of it is withdrawn, also when it is on again by then.
        stale: bool,
        _cancel: DropGuard,
    },
    Live {
        spec: VideoSpec,
        video: Box<dyn LocalVideo>,
    },
    Withdrawing,
    /// It failed: again at this time.
    Waiting(Instant),
}

impl RoomCamera {
    fn deadline(&self) -> Option<Instant> {
        match self.publication {
            Publication::Waiting(at) => Some(at),
            _ => None,
        }
    }
}

impl Call {
    /// When something about the camera is due.
    pub(super) fn camera_deadline(&self) -> Option<Instant> {
        let retry = match &self.media {
            Media::Live { camera, .. } => camera.deadline(),
            _ => None,
        };
        // While the camera opens no format is picked: a change whose time
        // has passed must not wake the task over and over.
        let change = self.camera.pick.deadline().filter(|_| self.camera.picking);
        retry.into_iter().chain(change).min()
    }
}

impl EngineTask {
    /// Turns the camera of the current call on or off.
    pub(super) fn set_camera(&mut self, on: bool) {
        if let Some(call) = self.call.as_mut()
            && call.camera.on != on
        {
            call.camera.on = on;
            // The user asks again.
            self.camera.gave_up = None;
        }
    }

    pub(super) fn note_viewers(&mut self, event: &VoiceInboundEvent) {
        if let Some(call) = self.call.as_mut() {
            call.camera.viewers.note(call.owner.channel, event);
        }
    }

    /// Brings the camera in line with what is wanted of it now.
    pub(super) async fn camera(&mut self) {
        let told = self.camera_step();
        if let Some(owner) = self.call.as_ref().map(|c| c.owner) {
            for kind in told {
                self.emit(owner, kind).await;
            }
        }
    }

    fn camera_step(&mut self) -> Vec<VoiceOutputKind> {
        let now = Instant::now();
        let mut out = Vec::new();
        let preview = self.video.preview_wanted();

        // On, as long as it may be sent and nothing went wrong.
        if let Some(call) = self.call.as_mut().filter(|c| c.camera.on) {
            if !call.camera_allowed {
                call.camera.fail(CameraProblem::NotAllowed, &mut out);
            } else if let Media::Live { camera, .. } = &mut call.media
                && camera.tries >= MAX_PUBLISH_TRIES
            {
                camera.tries = 0;
                call.camera.fail(CameraProblem::NotSent, &mut out);
            }
        }
        let on = |call: &Option<Call>| call.as_ref().is_some_and(|c| c.camera.on);
        let capture = self.camera.run(on(&self.call) || preview);
        let mut problem = None;
        if let Some(CaptureState::Ended(why)) = capture {
            problem = Some(why);
            if let Some(call) = self.call.as_mut().filter(|c| c.camera.on) {
                call.camera.fail(why, &mut out);
            }
        }
        self.video.preview_problem(problem.filter(|_| preview));

        self.publish_camera(capture, now);
        self.show_camera(on(&self.call), preview);

        if let Some(call) = self.call.as_mut() {
            let state = match &call.media {
                _ if !call.camera.on => CameraState::Off,
                Media::Live { camera, .. }
                    if matches!(camera.publication, Publication::Live { .. }) =>
                {
                    CameraState::On
                }
                _ => CameraState::Starting,
            };
            if state != call.camera.told {
                call.camera.told = state;
                out.push(VoiceOutputKind::Camera(state));
            }
        }
        out
    }

    /// Publishes the camera in the live room, withdraws it, or replaces a
    /// publication that no longer fits.
    fn publish_camera(&mut self, capture: Option<CaptureState>, now: Instant) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let on = call.camera.on;
        if !on {
            call.camera.pick = FormatPick::default();
        }
        // Nothing while the camera opens: what is published stays, for the
        // next pictures.
        let spec = match capture {
            Some(CaptureState::Running(size)) if on => {
                Some(call.camera.spec(self.camera.settings, size, now))
            }
            _ => None,
        };
        call.camera.picking = spec.is_some();
        let secured = call.secured;
        let Media::Live {
            id,
            room,
            camera,
            restoring,
            ..
        } = &mut call.media
        else {
            return;
        };
        let id = *id;
        match &mut camera.publication {
            Publication::Publishing { stale, .. } => *stale |= !on,
            Publication::Live { spec: sent, .. } if !on || spec.is_some_and(|s| s != *sent) => {
                return self.withdraw_camera(id);
            }
            Publication::Waiting(at) if !on || *at <= now => {
                camera.publication = Publication::None;
            }
            _ => {}
        }
        if let Some(spec) = spec
            && secured
            && restoring.is_none()
            && matches!(camera.publication, Publication::None)
            && let Some(publish) = room.publish_video(spec)
        {
            let cancel = self.stop.child_token();
            camera.publication = Publication::Publishing {
                spec,
                stale: false,
                _cancel: cancel.clone().drop_guard(),
            };
            self.work.spawn(async move {
                let result = tokio::select! {
                    r = AssertUnwindSafe(publish).catch_unwind() => r.unwrap_or(Err(PublishFailed)),
                    () = cancel.cancelled() => Err(PublishFailed),
                };
                Done::CameraPublished { id, result }
            });
        }
    }

    /// The pictures go to the publication, the user's own tile and the
    /// preview.
    fn show_camera(&mut self, on: bool, preview: bool) {
        let owner = self
            .call
            .as_ref()
            .map(|c| (c.owner.session_id, c.camera.me));
        match owner.filter(|_| on) {
            Some((session, me)) => {
                let video = &mut self.video;
                self.camera
                    .own
                    .get_or_insert_with(|| video.own_camera(session, me));
            }
            None if self.camera.own.take().is_some() => self.video.no_own_camera(),
            None => {}
        }
        let stale = std::mem::take(&mut self.camera.stale_preview);
        match (preview, &self.camera.preview) {
            (true, started) if stale || started.is_none() => {
                self.camera.preview = Some(self.video.preview())
            }
            (false, Some(_)) => {
                self.camera.preview = None;
                self.video.no_preview();
            }
            _ => {}
        }
        let Some(capture) = &self.camera.capture else {
            return;
        };
        let live = match self.call.as_ref().map(|c| &c.media) {
            Some(Media::Live { camera, .. }) if on => match &camera.publication {
                Publication::Live { video, .. } => Some(video.sink()),
                _ => None,
            },
            _ => None,
        };
        capture.send_to(live);
        let screens = self.camera.own.iter().chain(&self.camera.preview);
        capture.show_on(screens.cloned().collect());
    }

    /// A publish of the camera in room `id` ended. The send slot is set on
    /// the room again, as for the microphone.
    pub(super) fn camera_published(
        &mut self,
        id: u64,
        result: Result<Box<dyn LocalVideo>, PublishFailed>,
    ) {
        let Some(Call {
            send,
            media:
                Media::Live {
                    id: live,
                    room,
                    camera,
                    ..
                },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        let Publication::Publishing { spec, stale, .. } = &camera.publication else {
            return;
        };
        let (spec, stale) = (*spec, *stale);
        match result {
            Ok(video) => {
                room.send_with(*send);
                camera.tries = 0;
                camera.publication = Publication::Live { spec, video };
                if stale {
                    self.withdraw_camera(id);
                }
            }
            Err(PublishFailed) => {
                camera.tries += 1;
                tracing::info!(target: "owncord_voice", tries = camera.tries, "camera not published");
                camera.publication =
                    Publication::Waiting(Instant::now() + retry_delay(camera.tries));
            }
        }
    }

    /// Ends the publication of the camera in room `id`; its pictures stop
    /// here at once.
    fn withdraw_camera(&mut self, id: u64) {
        let Some(Call {
            media: Media::Live {
                id: live, camera, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id || !matches!(camera.publication, Publication::Live { .. }) {
            return;
        }
        let was = std::mem::replace(&mut camera.publication, Publication::Withdrawing);
        let Publication::Live { video, .. } = was else {
            return;
        };
        if let Some(capture) = &self.camera.capture {
            capture.send_to(None);
        }
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(video.withdraw()).catch_unwind().await;
            Done::CameraWithdrawn { id }
        });
    }

    /// The publication is gone: a new one follows when it is wanted.
    pub(super) fn camera_withdrawn(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live {
                id: live, camera, ..
            },
            ..
        }) = self.call.as_mut()
            && *live == id
            && matches!(camera.publication, Publication::Withdrawing)
        {
            camera.publication = Publication::None;
        }
    }

    /// Replaces a publication the room no longer holds.
    pub(super) fn check_camera(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live { camera, .. },
            ..
        }) = &self.call
            && let Publication::Live { video, .. } = &camera.publication
            && !video.is_published()
        {
            self.withdraw_camera(id);
        }
    }
}
