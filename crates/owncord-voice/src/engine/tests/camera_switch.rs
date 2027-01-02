//! The camera goes over from one use to the next without a gap: to another
//! camera during a call, and from the preview to the call.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::DeviceId;

use super::super::task::OPEN_LIMIT;
use super::camera::{LARGE, SPEC, camera_log, on_air, pictures, publish, switch, told, wait};
use super::*;
use crate::camera::CameraError;

const KEPT: &str = r#"error:CameraKept { wanted: Some(DeviceId("usb")), kept: None }"#;

fn pick(h: &Harness, device: Option<&str>) {
    h.submit(VoiceDirective::SetDevices(DeviceSelection {
        camera: device.map(|d| DeviceId(d.into())),
        ..DeviceSelection::default()
    }));
}

fn opened(h: &Harness) -> Vec<Option<String>> {
    h.cameras.opened().into_iter().map(|r| r.device).collect()
}

/// Waits until a few more pictures reached the call.
async fn goes_on(h: &Harness) {
    let before = pictures(&h.script, 1);
    wait(h, "pictures", || pictures(&h.script, 1) > before + 2).await;
}

/// The call saw nothing of it: the same publication, and the camera never
/// left the state it was in.
async fn untouched(h: &mut Harness, owner: VoiceOwner) {
    goes_on(h).await;
    assert_eq!(camera_log(&h.script), [publish(1, SPEC)]);
    let told = h.outputs(owner).await;
    assert!(!told.iter().any(|o| o.contains("Camera")), "{told:?}");
}

#[tokio::test(start_paused = true)]
async fn a_camera_that_gives_no_picture_leaves_the_running_one_alone() {
    let (mut h, a) = on_air().await;
    h.cameras.only(Some("usb"));
    h.cameras.silence(true);
    pick(&h, Some("usb"));
    wait(&h, "second camera", || h.cameras.open_now() == 2).await;
    goes_on(&h).await;
    tokio::time::advance(OPEN_LIMIT).await;
    assert_eq!(told(&mut h, a, KEPT).await, [KEPT]);
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    untouched(&mut h, a).await;
    assert_eq!(opened(&h), [None, Some("usb".into())]);

    // It can be picked again.
    h.cameras.silence(false);
    pick(&h, None);
    pick(&h, Some("usb"));
    wait(&h, "third camera", || opened(&h).len() == 3).await;
    h.cameras.only(None);
    h.cameras.silence(true);
    untouched(&mut h, a).await;
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    h.engine.close().await;
}

/// What is refused may be the running camera under another name: it is tried
/// alone, and the first one comes back when that fails too.
#[tokio::test(start_paused = true)]
async fn a_refused_camera_is_tried_alone_and_the_first_one_comes_back() {
    let (mut h, a) = on_air().await;
    h.cameras.only(Some("usb"));
    h.cameras.refuse(Some(CameraError::Busy));
    pick(&h, Some("usb"));
    assert_eq!(told(&mut h, a, KEPT).await, [KEPT]);
    untouched(&mut h, a).await;
    let usb = || Some("usb".into());
    assert_eq!(opened(&h), [None, usb(), usb(), None]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_camera_that_opens_only_alone_takes_over() {
    let (mut h, a) = on_air().await;
    h.cameras.one_at_a_time();
    pick(&h, Some("usb"));
    let usb = || Some("usb".into());
    wait(&h, "alone", || opened(&h) == [None, usb(), usb()]).await;
    untouched(&mut h, a).await;
    assert_eq!(h.cameras.open_now(), 1);
    h.engine.close().await;
}

/// Flip twice on a phone, which runs one camera at a time: the first one is
/// back before the other gave a picture.
#[tokio::test(start_paused = true)]
async fn two_quick_flips_end_at_the_first_camera() {
    let (mut h, a) = on_air().await;
    h.cameras.one_at_a_time();
    h.cameras.only(Some("usb"));
    h.cameras.silence(true);
    let usb = || Some("usb".into());
    pick(&h, Some("usb"));
    wait(&h, "alone", || opened(&h) == [None, usb(), usb()]).await;
    pick(&h, None);
    wait(&h, "back", || opened(&h) == [None, usb(), usb(), None]).await;
    untouched(&mut h, a).await;

    // Both in one moment. The other one gives no pictures, so those that go
    // on are the first one's.
    pick(&h, Some("usb"));
    pick(&h, None);
    untouched(&mut h, a).await;
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    h.engine.close().await;
}

/// The user goes back to the running camera while the other one opens.
#[tokio::test(start_paused = true)]
async fn picking_the_running_camera_again_drops_the_other() {
    let (mut h, a) = on_air().await;
    h.cameras.only(Some("usb"));
    h.cameras.silence(true);
    pick(&h, Some("usb"));
    wait(&h, "second camera", || h.cameras.open_now() == 2).await;
    pick(&h, None);
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    tokio::time::advance(OPEN_LIMIT).await;
    untouched(&mut h, a).await;
    assert_eq!(opened(&h).len(), 2);
    h.engine.close().await;
}

/// The running one is unplugged while the other opens, which then is the
/// camera.
#[tokio::test(start_paused = true)]
async fn the_next_camera_takes_the_place_of_one_that_stops() {
    let (mut h, a) = on_air().await;
    h.cameras.stick(true);
    pick(&h, Some("usb"));
    wait(&h, "second camera", || opened(&h).len() == 2).await;
    h.cameras.end(Some(CameraError::Gone));
    wait(&h, "unplugged", || h.cameras.open_now() == 0).await;
    h.settle().await;
    h.cameras.end(None);
    h.cameras.stick(false);
    untouched(&mut h, a).await;
    assert_eq!(opened(&h).len(), 2);
    h.engine.close().await;
}

/// A driver that never answers holds up its own camera, and no other.
#[tokio::test(start_paused = true)]
async fn a_camera_that_hangs_does_not_hold_up_another() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.cameras.only(Some("usb"));
    h.cameras.stick(true);
    pick(&h, Some("usb"));
    switch(&h, a, true);
    wait(&h, "opening", || opened(&h).len() == 1).await;
    tokio::time::advance(OPEN_LIMIT).await;
    told(&mut h, a, "Camera(Off)").await;

    pick(&h, None);
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    goes_on(&h).await;
    h.cameras.stick(false);
    h.engine.close().await;
}

/// The preview closes in the same moment as the camera is turned on: it stays
/// open for the call.
#[tokio::test(start_paused = true)]
async fn a_preview_that_ends_with_the_camera_going_on_hands_it_over() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    for round in 1..=10 {
        let preview = h.engine.video().preview();
        preview.show(Some(LARGE));
        wait(&h, "picture", || preview.state() == VideoState::Showing).await;
        switch(&h, a, true);
        drop(preview);
        told(&mut h, a, "Camera(On)").await;
        assert_eq!(h.cameras.opened().len(), round, "opened once a round");
        switch(&h, a, false);
        told(&mut h, a, "Camera(Off)").await;
        wait(&h, "camera released", || h.cameras.open_now() == 0).await;
    }
    h.engine.close().await;
}
