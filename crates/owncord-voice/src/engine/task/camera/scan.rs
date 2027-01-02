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
    /// With when it must have given a picture, while it opens.
    pub(super) capture: Option<(Capture, Option<Instant>)>,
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
        let problem = match state_of(capture, *due) {
            CaptureState::Asking | CaptureState::Running(_) => {
                *due = None;
                return Step::GoOn;
            }
            CaptureState::Opening => {
                due.get_or_insert_with(|| Instant::now() + OPEN_LIMIT);
                return Step::GoOn;
            }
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
        self.scan.capture = Some((capture, Some(Instant::now() + OPEN_LIMIT)));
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

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use owncord_voice_api::video_channel;

    use super::*;
    use crate::camera::fake::FakeCameras;
    use crate::video::Painter;

    /// The engine waits for `changed`: one that is always ready keeps a
    /// processor busy.
    #[tokio::test(start_paused = true)]
    async fn a_scan_that_runs_wakes_nobody() {
        let (_views, stage) = video_channel();
        let mut painter = Painter::new(stage.clone());
        let mut camera = LocalCamera::new(Arc::new(FakeCameras::default()));
        assert!(matches!(camera.scan_step(true, false), Step::Start));
        camera.start_scan(painter.add("scan".into(), stage.scan()));
        let running = |camera: &LocalCamera| {
            let capture = camera.scan.capture.as_ref();
            capture.is_some_and(|(c, _)| matches!(c.state(), CaptureState::Running(_)))
        };
        while !running(&camera) {
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(5)))
                .await
                .unwrap();
        }
        // The turn of the engine for the camera that started.
        camera.changed().await;
        assert!(matches!(camera.scan_step(true, false), Step::GoOn));

        tokio::time::advance(OPEN_LIMIT).await;
        let woken = tokio::time::timeout(Duration::from_secs(1), camera.changed()).await;
        assert!(woken.is_err(), "nothing to do");
        camera.end_scan();
        painter.close().await;
    }
}
