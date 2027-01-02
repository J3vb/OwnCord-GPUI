//! This client's camera: opened while the call or a preview wants it, sent
//! while a room takes it.
//!
//! [`EngineTask::camera`] runs after everything the engine does and brings
//! the parts in line: the capture, its publication, what the screen shows
//! and what the client is told. Nothing else starts or stops them.

mod scan;

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use owncord_voice_api::{
    CameraProblem, CameraQuality, CameraState, DeviceId, PictureSize, VideoSettings, VoiceError,
    VoiceInboundEvent, VoiceOutputKind,
};
use tokio::time::Instant;

use self::scan::Scan;
use super::super::video::Own;
use super::super::video_format::FormatPick;
use super::publish_video::{CallVideo, budget, budgeted};
use super::{Call, EngineTask, sleep_until};
use crate::camera::{Cameras, Capture, CaptureRequest, CaptureState, closed, shape};
use crate::room::{Copies, VideoSpec};
use crate::video::TrackFrames;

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
    /// Another camera the user picked in a call, and when it must have given
    /// a picture. It opens beside the capture and takes over with it.
    next: Option<(Capture, Instant)>,
    /// The capture opens in the place of this camera, which comes back when
    /// it does not work.
    before: Option<Option<DeviceId>>,
    /// The threads of earlier captures, which may still hold a camera.
    last: Vec<JoinHandle<()>>,
    /// This one ended by itself: not opened again until somebody asks.
    gave_up: Option<(CaptureRequest, CameraProblem)>,
    /// The user's own tile, while the camera is on in a call.
    own: Option<TrackFrames>,
    preview: Option<TrackFrames>,
    /// A capture ended since the preview was started: its last picture must
    /// not stand for the next camera, or for one that stopped.
    stale_preview: bool,
    scan: Scan,
}

/// How `capture` does. One that still opens when it is `due` hangs.
fn state_of(capture: &Capture, due: Option<Instant>) -> CaptureState {
    match capture.state() {
        CaptureState::Opening if due.is_some_and(|due| due <= Instant::now()) => {
            tracing::warn!(target: "owncord_voice", "the camera did not open in time");
            CaptureState::Silent
        }
        state => state,
    }
}

impl LocalCamera {
    pub(super) fn new(cameras: Arc<dyn Cameras>) -> Self {
        Self {
            cameras,
            settings: VideoSettings::default(),
            device: None,
            capture: None,
            due: None,
            next: None,
            before: None,
            last: Vec::new(),
            gave_up: None,
            own: None,
            preview: None,
            stale_preview: false,
            scan: Scan::default(),
        }
    }

    /// Waits until a capture does something else, or should have.
    pub(super) async fn changed(&mut self) {
        async fn change(capture: Option<&mut Capture>) {
            match capture {
                Some(capture) => capture.changed().await,
                None => std::future::pending().await,
            }
        }
        let next_due = self.next.as_ref().map(|(_, due)| *due);
        let (scan, scan_due) = match &mut self.scan.capture {
            Some((capture, due)) => (Some(capture), Some(*due)),
            None => (None, None),
        };
        let due = [self.due, next_due, scan_due].into_iter().flatten().min();
        tokio::select! {
            () = change(self.capture.as_mut()) => {}
            () = change(self.next.as_mut().map(|(next, _)| next)) => {}
            () = change(scan) => {}
            () = sleep_until(due) => {}
        }
    }

    fn request(&self) -> CaptureRequest {
        CaptureRequest {
            device: self.device.clone(),
            quality: self.settings.camera,
            away: false,
        }
    }

    /// Captures while `wanted`, from the chosen camera in the chosen
    /// quality. How that goes. In a call, a camera that runs stays until
    /// another one works, and for good when that one does not, which `out`
    /// then tells.
    fn run(
        &mut self,
        wanted: bool,
        in_call: bool,
        out: &mut Vec<VoiceOutputKind>,
    ) -> Option<CaptureState> {
        if !wanted {
            self.end();
            (self.gave_up, self.before) = (None, None);
            return None;
        }
        self.switch(in_call, out);
        let request = self.request();
        self.gave_up.take_if(|(of, _)| *of != request);
        self.before.take_if(|before| *before == request.device);
        if self.next.is_none() && self.capture.as_ref().is_some_and(|c| c.request != request) {
            self.end();
        }
        let mut problem = None;
        match self.capture.as_ref().map(|c| state_of(c, self.due)) {
            Some(CaptureState::Running(_)) => (self.due, self.before) = (None, None),
            Some(CaptureState::Silent) => problem = Some(CameraProblem::Failed),
            Some(CaptureState::Ended(why)) => problem = Some(why),
            // The user may take a while to answer; the camera's own time
            // starts after it.
            Some(CaptureState::Asking) => self.due = None,
            Some(CaptureState::Opening) => {
                self.due.get_or_insert_with(|| Instant::now() + OPEN_LIMIT);
            }
            None => {}
        }
        if let Some(problem) = problem {
            self.end();
            match self.before.take() {
                Some(before) => self.keep(before, out),
                None => self.gave_up = Some((request, problem)),
            }
        }
        if let Some((_, problem)) = self.gave_up {
            return Some(CaptureState::Ended(problem));
        }
        if self.capture.is_none() {
            self.due = Some(Instant::now() + OPEN_LIMIT);
            self.capture = Some(self.start(self.request()));
        }
        self.capture.as_ref().map(Capture::state)
    }

    /// Goes over to another camera that the user picked, without a gap: it
    /// opens beside the one that runs (the current client's
    /// `cameraDeviceSwitch.ts`).
    fn switch(&mut self, in_call: bool, out: &mut Vec<VoiceOutputKind>) {
        let request = self.request();
        // The user went on to another one, or back to the first.
        if self
            .next
            .as_ref()
            .is_some_and(|(n, _)| n.request != request)
        {
            self.end_next();
        }
        let running = self
            .capture
            .as_ref()
            .filter(|c| in_call && matches!(c.state(), CaptureState::Running(_)));
        let Some(before) = running.map(|c| c.request.device.clone()) else {
            // Nothing to keep: the next one is the camera, open or not.
            if let Some(next) = self.next.take() {
                self.take_over(next);
            }
            return;
        };
        if before == request.device {
            return;
        }
        let Some((next, due)) = self.next.take() else {
            let due = Instant::now() + OPEN_LIMIT;
            self.next = Some((self.start(self.request()), due));
            return;
        };
        match state_of(&next, Some(due)) {
            CaptureState::Opening => self.next = Some((next, due)),
            CaptureState::Asking => self.next = Some((next, Instant::now() + OPEN_LIMIT)),
            CaptureState::Running(_) => self.take_over((next, due)),
            // It may be the same camera under another name, or one too many
            // for the USB port: once more, alone.
            CaptureState::Ended(CameraProblem::Busy | CameraProblem::Failed) => {
                self.last.extend(next.end());
                self.end();
                self.before = Some(before);
            }
            CaptureState::Ended(_) | CaptureState::Silent => {
                self.last.extend(next.end());
                self.keep(before, out);
            }
        }
    }

    /// The picked camera does not work: `before` is the one to use again.
    fn keep(&mut self, before: Option<DeviceId>, out: &mut Vec<VoiceOutputKind>) {
        tracing::info!(target: "owncord_voice", "the chosen camera does not work, the one before it stays");
        let wanted = std::mem::replace(&mut self.device, before.clone());
        let error = VoiceError::CameraKept {
            wanted,
            kept: before,
        };
        out.push(VoiceOutputKind::Error(error));
    }

    /// Opens a camera.
    fn start(&mut self, request: CaptureRequest) -> Capture {
        let last = std::mem::take(&mut self.last);
        Capture::start(self.cameras.clone(), request, last)
    }

    fn take_over(&mut self, (next, due): (Capture, Instant)) {
        self.end();
        (self.capture, self.due) = (Some(next), Some(due));
    }

    fn end_next(&mut self) {
        if let Some((next, _)) = self.next.take() {
            self.last.extend(next.end());
        }
    }

    fn end(&mut self) {
        self.end_next();
        self.due = None;
        if let Some(capture) = self.capture.take() {
            self.last.extend(capture.end());
            self.stale_preview = true;
        }
    }

    /// The call gets no pictures from now on.
    pub(super) fn stop_sending(&self) {
        if let Some(capture) = &self.capture {
            capture.send_to(None);
        }
    }

    /// Ends the captures and waits for their threads, a while.
    pub(super) async fn close(&mut self) {
        self.end();
        self.end_scan();
        let last = std::mem::take(&mut self.last);
        let closed = tokio::task::spawn_blocking(move || closed(&last));
        if !matches!(closed.await, Ok(true)) {
            tracing::warn!(target: "owncord_voice", "the camera did not close in time");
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
            test: None,
            format,
            hardware,
            size,
            fps: shape(settings.camera).1,
            bitrate: budgeted(bitrate(settings.camera), budget),
            copies: match settings.camera {
                CameraQuality::Source => Copies::Off,
                _ => Copies::On,
            },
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

    /// The camera is open, and nobody wants it any more.
    pub(super) fn camera_idles(&self) -> bool {
        self.camera.capture.is_some()
            && !self.call.as_ref().is_some_and(|c| c.camera.on)
            && !self.video.preview_wanted()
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
            if !call.rights.camera {
                call.camera.fail(CameraProblem::NotAllowed, &mut out);
            } else if call.gave_up_sending(Own::Camera) {
                call.camera.fail(CameraProblem::NotSent, &mut out);
            }
        }
        let on = |call: &Option<Call>| call.as_ref().is_some_and(|c| c.camera.on);
        let in_call = on(&self.call);
        let in_use = in_call || preview;
        if in_use {
            // Its camera closes before another one opens.
            self.camera.end_scan();
        }
        let capture = self.camera.run(in_use, in_call, &mut out);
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
        self.scan_camera(in_use);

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
        let budget = budget(call.video.rules.cap, Own::Camera, call.screen.on());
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
