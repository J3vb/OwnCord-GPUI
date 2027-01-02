//! The camera while the user points it at a code: the one that looks away
//! from them, for the screen only. The call and the preview go first, as a
//! phone runs one camera at a time.

use owncord_voice_api::{CameraProblem, CameraQuality};
use tokio::time::Instant;

use super::super::EngineTask;
use super::{LocalCamera, OPEN_LIMIT, state_of};
use crate::camera::{Capture, CaptureRequest, CaptureState};
use crate::video::TrackFrames;

/// The scan's camera.
#[derive(Default)]
pub(super) struct Scan {
    /// With when it must have given a picture.
    pub(super) capture: Option<(Capture, Instant)>,
    /// It ended by itself: not opened again until somebody asks.
    gave_up: Option<CameraProblem>,
}

/// What there is to do for the scan.
enum Step {
    Start,
    GoOn,
    /// It shows nothing, and maybe why.
    Off(Option<CameraProblem>),
}

impl LocalCamera {
    fn scan_step(&mut self, wanted: bool, in_use: bool) -> Step {
        if !wanted || in_use {
            self.end_scan();
            self.scan.gave_up = None;
            return Step::Off(wanted.then_some(CameraProblem::Busy));
        }
        if let Some(problem) = self.scan.gave_up {
            return Step::Off(Some(problem));
        }
        let Some((capture, due)) = &mut self.scan.capture else {
            return Step::Start;
        };
        let problem = match state_of(capture, Some(*due)) {
            CaptureState::Asking => {
                *due = Instant::now() + OPEN_LIMIT;
                return Step::GoOn;
            }
            CaptureState::Opening | CaptureState::Running(_) => return Step::GoOn,
            CaptureState::Silent => CameraProblem::Failed,
            CaptureState::Ended(why) => why,
        };
        self.end_scan();
        self.scan.gave_up = Some(problem);
        Step::Off(Some(problem))
    }

    fn start_scan(&mut self, screen: TrackFrames) {
        let request = CaptureRequest {
            away: true,
            // Enough to read a code, whatever calls are set to.
            quality: CameraQuality::Medium,
            ..self.request()
        };
        let capture = self.start(request);
        capture.show_on(vec![screen]);
        self.scan.capture = Some((capture, Instant::now() + OPEN_LIMIT));
    }

    pub(super) fn end_scan(&mut self) {
        if let Some((capture, _)) = self.scan.capture.take() {
            self.last.extend(capture.end());
        }
    }
}

impl EngineTask {
    /// Brings the scan in line with the screen, and with the camera being
    /// `in_use`.
    pub(super) fn scan_camera(&mut self, in_use: bool) {
        let wanted = self.video.scan_wanted();
        match self.camera.scan_step(wanted, in_use) {
            Step::Start => {
                let screen = self.video.scan();
                self.camera.start_scan(screen);
            }
            Step::GoOn => {}
            Step::Off(problem) => self.video.no_scan(problem),
        }
    }
}
