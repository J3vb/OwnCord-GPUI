//! The camera that reads a code: the one that looks away from the user, and
//! only while nothing else uses a camera.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{
    CameraProblem, CameraQuality, DeviceId, DeviceInfo, DeviceKind, Facing, VideoSettings,
};

use super::super::task::OPEN_LIMIT;
use super::camera::{LARGE, asked, on_air, switch, told, wait};
use super::*;
use crate::camera::CameraError;

fn phone(h: &Harness) {
    let camera = |id: &str, facing| DeviceInfo {
        id: DeviceId(id.into()),
        name: id.into(),
        kind: DeviceKind::Camera,
        is_default: id == "front",
        facing: Some(facing),
    };
    h.cameras.set_devices(vec![
        camera("front", Facing::Front),
        camera("back", Facing::Back),
        camera("wide", Facing::Back),
    ]);
    h.cameras.one_at_a_time();
}

fn opened(h: &Harness) -> Vec<Option<String>> {
    h.cameras.opened().into_iter().map(|r| r.device).collect()
}

#[tokio::test(start_paused = true)]
async fn a_scan_opens_the_camera_that_looks_away() {
    let h = Harness::new();
    phone(&h);
    h.submit(VoiceDirective::SetVideo(VideoSettings {
        camera: CameraQuality::Low,
        format: None,
    }));
    let scan = h.engine.video().scan();
    h.settle().await;
    assert!(h.cameras.opened().is_empty(), "not visible yet");
    scan.show(Some(LARGE));
    wait(&h, "picture", || scan.take().is_some()).await;
    wait(&h, "next picture", || scan.take().is_some()).await;
    assert_eq!(opened(&h), [Some("back".into())]);
    let asked = h.cameras.opened()[0].clone();
    assert_eq!(
        (asked.width, asked.height),
        (1280, 720),
        "a code is readable"
    );
    scan.show(None);
    wait(&h, "camera released", || h.cameras.open_now() == 0).await;
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_scan_says_why_there_is_no_picture_and_works_the_next_time() {
    let h = Harness::new();
    let scan = h.engine.video().scan();
    h.cameras.refuse(Some(CameraError::Denied));
    scan.show(Some(LARGE));
    let denied = VideoState::NoCamera(CameraProblem::Denied);
    wait(&h, "problem", || scan.state() == denied).await;
    h.settle().await;
    // No camera says which way it looks: the chosen one.
    assert_eq!(opened(&h), [None], "not tried over and over");

    h.cameras.refuse(None);
    scan.show(None);
    h.settle().await;
    scan.show(Some(LARGE));
    wait(&h, "picture", || scan.state() == VideoState::Showing).await;

    // Its last picture does not stay when it stops.
    h.cameras.end(Some(CameraError::Gone));
    let stopped = VideoState::NoCamera(CameraProblem::Stopped);
    wait(&h, "no last picture", || scan.state() == stopped).await;
    assert_eq!(h.cameras.open_now(), 0);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_scan_that_hangs_is_given_up_but_the_user_may_take_their_time() {
    let h = Harness::new();
    h.cameras.ask(true);
    h.cameras.silence(true);
    let scan = h.engine.video().scan();
    scan.show(Some(LARGE));
    asked(&h).await;
    for _ in 0..3 {
        tokio::time::advance(OPEN_LIMIT).await;
        h.settle().await;
    }
    assert_eq!(scan.state(), VideoState::Waiting);
    h.cameras.ask(false);
    wait(&h, "opening", || h.cameras.open_now() == 1).await;
    tokio::time::advance(OPEN_LIMIT).await;
    let failed = VideoState::NoCamera(CameraProblem::Failed);
    wait(&h, "given up", || scan.state() == failed).await;
    h.engine.close().await;
}

/// A phone runs one camera at a time: what the others in the call see stays.
#[tokio::test(start_paused = true)]
async fn a_scan_takes_no_camera_from_the_call() {
    let (mut h, a) = on_air().await;
    phone(&h);
    let scan = h.engine.video().scan();
    scan.show(Some(LARGE));
    let busy = VideoState::NoCamera(CameraProblem::Busy);
    wait(&h, "busy", || scan.state() == busy).await;
    assert_eq!(opened(&h), [None]);

    // It starts once the camera is off, and goes when it is on again.
    switch(&h, a, false);
    wait(&h, "picture", || scan.state() == VideoState::Showing).await;
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    wait(&h, "busy again", || scan.state() == busy).await;
    assert_eq!(opened(&h), [None, Some("back".into()), None]);
    assert_eq!(h.cameras.open_now(), 1);
    h.engine.close().await;
}
