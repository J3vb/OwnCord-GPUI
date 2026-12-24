//! This client's camera: opened while the call or a preview wants it, sent
//! while a room takes it.
//!
//! [`EngineTask::camera`] runs after everything the engine does and brings
//! the parts in line: the capture, its publication, what the screen shows
//! and what the client is told. Nothing else starts or stops them.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use owncord_voice_api::{
    CameraProblem, CameraQuality, CameraState, DeviceId, PictureSize, VideoSettings, VoiceError,
    VoiceInboundEvent, VoiceOutputKind,
};
use tokio::time::Instant;

use super::super::video::Own;
use super::super::video_format::FormatPick;
use super::publish_video::{CallVideo, budget, budgeted};
use super::{Call, EngineTask, sleep_until};
use crate::camera::{Cameras, Capture, CaptureRequest, CaptureState, shape};
use crate::room::VideoSpec;
use crate::video::TrackFrames;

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

    /// The call gets no pictures from now on.
    pub(super) fn stop_sending(&self) {
        if let Some(capture) = &self.capture {
            capture.send_to(None);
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
#[derive(Default)]
pub(super) struct CallCamera {
    pub(super) on: bool,
    pick: FormatPick,
    /// The format was picked in the last step: only then can a planned
    /// change of it be made.
    picking: bool,
    /// The state last told.
    told: CameraState,
}

impl CallCamera {
    /// The camera went off by itself.
    fn fail(&mut self, problem: CameraProblem, out: &mut Vec<VoiceOutputKind>) {
        tracing::info!(target: "owncord_voice", ?problem, "the camera went off");
        self.on = false;
        out.push(VoiceOutputKind::Error(VoiceError::Camera(problem)));
    }

    /// What to publish pictures of this `size` with, in at most `budget`.
    fn spec(
        &mut self,
        video: &CallVideo,
        budget: u64,
        settings: VideoSettings,
        size: PictureSize,
        now: Instant,
    ) -> VideoSpec {
        let (format, hardware) = video.format(&mut self.pick, settings.format, now);
        VideoSpec {
            screen: None,
            format,
            hardware,
            size,
            fps: shape(settings.camera).1,
            bitrate: budgeted(bitrate(settings.camera), budget),
            copies: settings.camera != CameraQuality::Source,
        }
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

impl Call {
    /// When a planned change of the camera's format is due.
    pub(super) fn camera_deadline(&self) -> Option<Instant> {
        // While the camera opens no format is picked: a change whose time
        // has passed must not wake the task over and over.
        self.camera.pick.deadline().filter(|_| self.camera.picking)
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
            call.video.viewers.note(call.owner.channel, event);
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
            } else if call.gave_up_sending(Own::Camera) {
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
            let state = match (call.camera.on, call.own_video(Own::Camera)) {
                (false, _) => CameraState::Off,
                (true, Some(_)) => CameraState::On,
                (true, None) => CameraState::Starting,
            };
            if state != call.camera.told {
                call.camera.told = state;
                out.push(VoiceOutputKind::Camera(state));
            }
        }
        out
    }

    fn publish_camera(&mut self, capture: Option<CaptureState>, now: Instant) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let on = call.camera.on;
        if !on {
            call.camera.pick = FormatPick::default();
        }
        let budget = budget(call.video.cap, Own::Camera, call.screen.on());
        // Nothing while the camera opens: what is published stays, for the
        // next pictures.
        let spec = match capture {
            Some(CaptureState::Running(size)) if on => {
                let settings = self.camera.settings;
                Some(call.camera.spec(&call.video, budget, settings, size, now))
            }
            _ => None,
        };
        call.camera.picking = spec.is_some();
        self.publish_video(Own::Camera, on, spec, now);
    }

    /// The pictures go to the publication, the user's own tile and the
    /// preview.
    fn show_camera(&mut self, on: bool, preview: bool) {
        let owner = self.call.as_ref().map(|c| (c.owner.session_id, c.video.me));
        match owner.filter(|_| on) {
            Some((session, me)) => {
                let video = &mut self.video;
                self.camera
                    .own
                    .get_or_insert_with(|| video.own(session, me, Own::Camera));
            }
            None if self.camera.own.take().is_some() => self.video.no_own(Own::Camera),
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
        let call = self.call.as_ref().filter(|_| on);
        let live = call.and_then(|c| c.own_video(Own::Camera));
        capture.send_to(live);
        let screens = self.camera.own.iter().chain(&self.camera.preview);
        capture.show_on(screens.cloned().collect());
    }
}
