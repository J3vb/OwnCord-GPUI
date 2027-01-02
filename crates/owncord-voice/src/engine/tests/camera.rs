//! This client's camera in a call. The capture thread runs in real time, so
//! these wait for it in a blocking task, which keeps the paused clock still.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{
    CameraProblem, CameraQuality, DeviceId, VideoFormat, VideoSettings, VideoView,
};

use super::super::task::OPEN_LIMIT;
use super::super::video_format::DOWN_AFTER;
use super::*;
use crate::camera::CameraError;

pub(super) const LARGE: PictureSize = PictureSize {
    width: 1280,
    height: 720,
};

pub(super) const SPEC: VideoSpec = VideoSpec {
    screen: None,
    test: None,
    format: VideoFormat::Vp8,
    hardware: false,
    size: LARGE,
    fps: 30,
    bitrate: 1_700_000,
    copies: Copies::On,
};

/// Waits until `done`, 5 seconds at most.
pub(super) async fn wait(h: &Harness, what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        h.settle().await;
        if done() {
            return;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
            .await
            .unwrap();
        tokio::time::advance(Duration::from_millis(10)).await;
    }
    panic!("not in time: {what}");
}

/// The time in which a capture thread says that it waits for the user.
pub(super) async fn asked(h: &Harness) {
    for _ in 0..20 {
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
            .await
            .unwrap();
        h.settle().await;
    }
}

/// Waits for `last` and returns everything told about the camera until then.
pub(super) async fn told(h: &mut Harness, owner: VoiceOwner, last: &str) -> Vec<String> {
    let mut all = Vec::new();
    for _ in 0..500 {
        let new = h.outputs(owner).await;
        all.extend(new.into_iter().filter(|o| o.contains("Camera")));
        if all.iter().any(|o| o == last) {
            return all;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
            .await
            .unwrap();
        tokio::time::advance(Duration::from_millis(10)).await;
    }
    panic!("not {last} but {all:?}");
}

/// What the rooms were asked about the camera.
pub(super) fn camera_log(script: &Script) -> Vec<Log> {
    let about = |l: &Log| {
        matches!(
            l,
            Log::PublishVideo { .. } | Log::ChangeVideo { .. } | Log::WithdrawVideo { .. }
        )
    };
    script.log().into_iter().filter(about).collect()
}

pub(super) fn publish(room: u64, spec: VideoSpec) -> Log {
    Log::PublishVideo { room, spec }
}

pub(super) fn pictures(script: &Script, room: u64) -> usize {
    let pictures = script.pictures.lock().unwrap();
    pictures.get(&room).copied().unwrap_or_default()
}

pub(super) fn switch(h: &Harness, owner: VoiceOwner, on: bool) {
    h.submit(VoiceDirective::SetCamera { owner, on });
}

fn rights(camera: bool) -> RoomSignal {
    RoomSignal::Rights(Rights {
        camera,
        ..Rights::ALL
    })
}

/// A call with the camera on.
pub(super) async fn on_air() -> (Harness, VoiceOwner) {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    switch(&h, a, true);
    assert_eq!(
        told(&mut h, a, "Camera(On)").await,
        ["Camera(Starting)", "Camera(On)"]
    );
    (h, a)
}

fn own_tile(h: &Harness, owner: VoiceOwner) -> VideoView {
    let me = VideoSource {
        user: uid(ME),
        kind: VideoKind::Camera,
    };
    let tile = h.engine.video().open(owner.session_id, me);
    tile.show(Some(LARGE));
    tile
}

#[tokio::test(start_paused = true)]
async fn the_camera_is_sent_and_shown_to_the_user_until_it_goes_off() {
    let (mut h, a) = on_air().await;
    assert_eq!(camera_log(&h.script), [publish(1, SPEC)]);
    let tile = own_tile(&h, a);
    wait(&h, "pictures", || {
        pictures(&h.script, 1) > 2 && tile.state() == VideoState::Showing
    })
    .await;
    // The room is not asked for what comes from here.
    let asked = h.script.log().into_iter().any(
        |l| matches!(l, Log::Video { wanted, .. } if wanted.keys().any(|s| s.user == uid(ME))),
    );
    assert!(!asked);

    switch(&h, a, false);
    assert_eq!(told(&mut h, a, "Camera(Off)").await, ["Camera(Off)"]);
    wait(&h, "camera released", || h.cameras.open_now() == 0).await;
    assert_eq!(camera_log(&h.script)[1..], [Log::WithdrawVideo { room: 1 }]);
    assert_ne!(tile.state(), VideoState::Showing);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn the_camera_keeps_running_over_a_rejoin() {
    let (mut h, a) = on_air().await;
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    tokio::time::advance(Duration::from_secs(5)).await;
    assert_eq!(
        told(&mut h, a, "Camera(On)").await,
        ["Camera(Starting)", "Camera(On)"]
    );
    wait(&h, "pictures", || pictures(&h.script, 2) > 0).await;
    assert_eq!(camera_log(&h.script), [publish(1, SPEC), publish(2, SPEC)]);
    assert_eq!(h.cameras.opened().len(), 1, "opened once");
    h.engine.close().await;
    assert_eq!(h.cameras.open_now(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_camera_that_may_not_be_sent_goes_off_and_stays_off() {
    let (mut h, a) = on_air().await;
    h.script.signal(1, rights(false)).await;
    let off = ["error:Camera(NotAllowed)", "Camera(Off)"];
    assert_eq!(told(&mut h, a, "Camera(Off)").await, off);
    h.script.signal(1, rights(true)).await;
    wait(&h, "camera released", || h.cameras.open_now() == 0).await;
    assert_eq!(camera_log(&h.script).len(), 2);

    // Without the right it does not start at all.
    h.script.signal(1, rights(false)).await;
    h.settle().await;
    switch(&h, a, true);
    assert_eq!(
        told(&mut h, a, "error:Camera(NotAllowed)").await,
        ["error:Camera(NotAllowed)"]
    );
    assert_eq!(h.cameras.opened().len(), 1);
    h.engine.close().await;
}

/// The right goes away while the camera is being published and comes back,
/// and the user turns the camera on again: the media server dropped what
/// that publish made, so it is replaced.
#[tokio::test(start_paused = true)]
async fn a_publish_the_right_was_missing_for_is_replaced() {
    let mut h = Harness::new();
    let a = owner(1);
    let publishing = h.script.hold_video();
    h.start(a, KeyRole::Holder);
    switch(&h, a, true);
    wait(&h, "publish", || !camera_log(&h.script).is_empty()).await;
    h.script.signal(1, rights(false)).await;
    h.settle().await;
    h.script.signal(1, rights(true)).await;
    h.settle().await;
    switch(&h, a, true);
    h.settle().await;
    publishing.send(true).unwrap();
    wait(&h, "second publish", || camera_log(&h.script).len() == 3).await;
    assert_eq!(
        camera_log(&h.script),
        [
            publish(1, SPEC),
            Log::WithdrawVideo { room: 1 },
            publish(1, SPEC)
        ]
    );
    told(&mut h, a, "Camera(On)").await;
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_camera_that_fails_goes_off_with_its_reason_and_can_be_tried_again() {
    let (mut h, a) = on_air().await;
    h.cameras.end(Some(CameraError::Gone));
    assert_eq!(
        told(&mut h, a, "Camera(Off)").await,
        ["error:Camera(Stopped)", "Camera(Off)"]
    );
    h.cameras.end(None);
    h.cameras.refuse(Some(CameraError::Busy));
    // The refusal waits until the start is told: one that comes before that
    // is told as an error alone (G-938).
    h.cameras.stick(true);
    switch(&h, a, true);
    assert_eq!(
        told(&mut h, a, "Camera(Starting)").await,
        ["Camera(Starting)"]
    );
    h.cameras.stick(false);
    assert_eq!(
        told(&mut h, a, "Camera(Off)").await,
        ["error:Camera(Busy)", "Camera(Off)"]
    );
    h.cameras.refuse(None);
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    assert_eq!(h.cameras.opened().len(), 3);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn another_limit_goes_on_in_the_same_publication_and_another_size_does_not() {
    let (mut h, a) = on_air().await;
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: capped_at(300_000),
    });
    h.settle().await;
    let capped = VideoSpec {
        bitrate: 300_000,
        ..SPEC
    };
    let change = |spec| Log::ChangeVideo { room: 1, spec };
    let mut want = vec![publish(1, SPEC), change(capped)];
    assert_eq!(camera_log(&h.script), want);
    assert_eq!(h.cameras.opened().len(), 1, "the camera is left alone");

    let settings = VideoSettings {
        camera: CameraQuality::Low,
        format: None,
    };
    h.submit(VoiceDirective::SetVideo(settings));
    // The old publication stays until the camera gives the new pictures.
    told(&mut h, a, "Camera(On)").await;
    let small = PictureSize {
        width: 640,
        height: 360,
    };
    let low = VideoSpec {
        size: small,
        fps: 15,
        ..capped
    };
    want.extend([Log::WithdrawVideo { room: 1 }, publish(1, low)]);
    assert_eq!(camera_log(&h.script), want);
    assert_eq!(h.cameras.opened().len(), 2);
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    h.engine.close().await;
}

/// Another camera of the same shape takes over in the same publication.
#[tokio::test(start_paused = true)]
async fn another_camera_keeps_the_publication() {
    let (h, _) = on_air().await;
    h.submit(VoiceDirective::SetDevices(DeviceSelection {
        camera: Some(DeviceId("usb".into())),
        ..DeviceSelection::default()
    }));
    wait(&h, "second camera", || h.cameras.opened().len() == 2).await;
    let before = pictures(&h.script, 1);
    wait(&h, "pictures", || pictures(&h.script, 1) > before + 2).await;
    let opened = h.cameras.opened();
    assert_eq!(opened[1].device.as_deref(), Some("usb"));
    assert_eq!(camera_log(&h.script), [publish(1, SPEC)]);
    h.engine.close().await;
}

/// A phone that is turned swaps the sides of the pictures: they go on in the
/// same publication, and nobody loses them.
#[tokio::test(start_paused = true)]
async fn a_phone_that_is_turned_keeps_the_publication() {
    let (mut h, a) = on_air().await;
    let upright = VideoSpec {
        size: PictureSize {
            width: LARGE.height,
            height: LARGE.width,
        },
        ..SPEC
    };
    let change = |spec| Log::ChangeVideo { room: 1, spec };
    let mut want = vec![publish(1, SPEC)];
    for (turned, spec) in [(true, upright), (false, SPEC)] {
        h.cameras.turn(turned);
        want.push(change(spec));
        wait(&h, "turned", || camera_log(&h.script).len() == want.len()).await;
        assert_eq!(camera_log(&h.script), want);
    }
    let told = h.outputs(a).await;
    assert!(!told.iter().any(|o| o.contains("Camera")), "{told:?}");
    assert_eq!(h.cameras.opened().len(), 1);
    h.engine.close().await;
}

/// The system asks the user for the camera: the time to open starts only at
/// the answer.
#[tokio::test(start_paused = true)]
async fn a_camera_waits_for_the_user_s_answer() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.cameras.ask(true);
    switch(&h, a, true);
    told(&mut h, a, "Camera(Starting)").await;
    asked(&h).await;
    tokio::time::advance(OPEN_LIMIT * 2).await;
    h.settle().await;
    h.cameras.ask(false);
    assert_eq!(told(&mut h, a, "Camera(On)").await, ["Camera(On)"]);
    assert_eq!(h.cameras.opened().len(), 1);
    h.engine.close().await;
}

/// A call whose camera is on in VP9, the format that was chosen.
async fn in_vp9(a: VoiceOwner) -> Harness {
    let mut h = Harness::new();
    *h.script.encoders.lock().unwrap() = Encoders {
        vp9: true,
        ..Encoders::default()
    };
    h.submit(VoiceDirective::SetVideo(VideoSettings {
        format: Some(VideoFormat::Vp9),
        ..VideoSettings::default()
    }));
    h.start(a, KeyRole::Holder);
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    h
}

#[tokio::test(start_paused = true)]
async fn vp8_is_sent_while_somebody_cannot_show_the_chosen_format() {
    let a = owner(1);
    let mut h = in_vp9(a).await;
    let vp9 = VideoSpec {
        format: VideoFormat::Vp9,
        ..SPEC
    };
    assert_eq!(camera_log(&h.script), [publish(1, vp9)]);
    h.submit(signal(a, VoiceInboundEvent::State(participant(3))));
    h.settle().await;
    assert_eq!(camera_log(&h.script).len(), 1, "they may still say so");
    tokio::time::advance(DOWN_AFTER).await;
    told(&mut h, a, "Camera(On)").await;
    assert_eq!(
        camera_log(&h.script)[1..],
        [Log::WithdrawVideo { room: 1 }, publish(1, SPEC)]
    );
    h.engine.close().await;
}

/// Passes `time` on the paused clock, which moves only when nothing is left
/// to do: an engine that wakes itself over and over stops it.
async fn idle(time: Duration) {
    let (tx, late) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        let _ = tx.send(());
    });
    tokio::select! {
        () = tokio::time::sleep(time) => {}
        _ = late => panic!("the engine is never idle"),
    }
}

/// The time for a planned change of the format passes while the camera opens
/// again in another quality: the change is made with its first picture.
#[tokio::test(start_paused = true)]
async fn a_change_of_format_waits_for_the_camera_that_opens() {
    let a = owner(1);
    let mut h = in_vp9(a).await;
    h.submit(signal(a, VoiceInboundEvent::State(participant(3))));
    h.settle().await;
    h.cameras.stick(true);
    h.submit(VoiceDirective::SetVideo(VideoSettings {
        camera: CameraQuality::Source,
        format: Some(VideoFormat::Vp9),
    }));
    wait(&h, "opened again", || h.cameras.opened().len() == 2).await;
    idle(DOWN_AFTER * 2).await;
    assert_eq!(camera_log(&h.script).len(), 1);

    h.cameras.stick(false);
    told(&mut h, a, "Camera(On)").await;
    let source = VideoSpec {
        size: PictureSize {
            width: 3840,
            height: 2160,
        },
        bitrate: 8_000_000,
        copies: Copies::Off,
        ..SPEC
    };
    assert_eq!(
        camera_log(&h.script)[1..],
        [Log::WithdrawVideo { room: 1 }, publish(1, source)]
    );
    h.engine.close().await;
}

/// A camera the system never opens goes off with an error, and works again
/// once the system does.
#[tokio::test(start_paused = true)]
async fn a_camera_that_hangs_goes_off() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.cameras.stick(true);
    switch(&h, a, true);
    wait(&h, "opening", || h.cameras.opened().len() == 1).await;
    tokio::time::advance(OPEN_LIMIT).await;
    assert_eq!(
        told(&mut h, a, "Camera(Off)").await,
        ["Camera(Starting)", "error:Camera(Failed)", "Camera(Off)"]
    );
    idle(OPEN_LIMIT).await;

    h.cameras.stick(false);
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    wait(&h, "one camera", || h.cameras.open_now() == 1).await;
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_camera_that_cannot_be_published_goes_off_after_some_tries() {
    let mut h = Harness::new();
    for _ in 0..MAX_PUBLISH_TRIES {
        h.script.hold_video().send(false).unwrap();
    }
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    switch(&h, a, true);
    for tries in 1..=MAX_PUBLISH_TRIES as usize {
        wait(&h, "publish", || camera_log(&h.script).len() == tries).await;
        tokio::time::advance(Duration::from_secs(8)).await;
    }
    assert_eq!(
        told(&mut h, a, "Camera(Off)").await,
        ["Camera(Starting)", "error:Camera(NotSent)", "Camera(Off)"]
    );
    // Asked again, it works.
    switch(&h, a, true);
    told(&mut h, a, "Camera(On)").await;
    h.engine.close().await;
}

/// After a reconnect the SDK publishes the camera again; when that failed,
/// or was not encrypted, the engine does.
#[tokio::test(start_paused = true)]
async fn a_camera_the_room_lost_is_published_again() {
    let (mut h, a) = on_air().await;
    for signals in [
        vec![RoomSignal::Reconnecting, RoomSignal::Reconnected],
        vec![RoomSignal::Withdrawn],
    ] {
        let before = camera_log(&h.script).len();
        for signal in signals {
            h.script.video_gone.store(true, Ordering::SeqCst);
            h.script.signal(1, signal).await;
        }
        told(&mut h, a, "Camera(On)").await;
        assert_eq!(
            camera_log(&h.script)[before..],
            [Log::WithdrawVideo { room: 1 }, publish(1, SPEC)]
        );
    }
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_preview_opens_the_camera_without_a_call() {
    let h = Harness::new();
    let preview = h.engine.video().preview();
    h.settle().await;
    assert!(h.cameras.opened().is_empty(), "not visible yet");
    h.cameras.refuse(Some(CameraError::Denied));
    preview.show(Some(LARGE));
    wait(&h, "problem", || {
        preview.state() == VideoState::NoCamera(CameraProblem::Denied)
    })
    .await;
    assert_eq!(h.cameras.opened().len(), 1, "not tried over and over");

    // Another camera is chosen.
    h.cameras.refuse(None);
    h.submit(VoiceDirective::SetDevices(DeviceSelection {
        camera: Some(DeviceId("usb".into())),
        ..DeviceSelection::default()
    }));
    wait(&h, "picture", || preview.state() == VideoState::Showing).await;

    // The next one does not work: the last picture of the other goes.
    h.cameras.refuse(Some(CameraError::Busy));
    h.submit(VoiceDirective::SetDevices(DeviceSelection {
        camera: Some(DeviceId("other".into())),
        ..DeviceSelection::default()
    }));
    wait(&h, "no old picture", || {
        preview.state() == VideoState::NoCamera(CameraProblem::Busy)
    })
    .await;
    h.cameras.refuse(None);
    h.submit(VoiceDirective::SetDevices(DeviceSelection::default()));
    wait(&h, "picture", || preview.state() == VideoState::Showing).await;

    // Its plug is pulled.
    h.cameras.end(Some(CameraError::Gone));
    wait(&h, "no last picture", || {
        preview.state() == VideoState::NoCamera(CameraProblem::Stopped)
    })
    .await;
    preview.show(None);
    wait(&h, "camera released", || h.cameras.open_now() == 0).await;
    h.engine.close().await;
}

/// The camera a preview has open is the one the call sends, and the preview
/// goes on after the call.
#[tokio::test(start_paused = true)]
async fn the_preview_and_the_call_share_the_camera() {
    let (mut h, a) = on_air().await;
    let preview = h.engine.video().preview();
    preview.show(Some(LARGE));
    wait(&h, "picture", || preview.state() == VideoState::Showing).await;
    h.submit(VoiceDirective::Disconnect {
        owner: a,
        reason: DisconnectReason::UserLeft,
    });
    h.outputs(a).await;
    drop(preview.take());
    wait(&h, "next picture", || preview.take().is_some()).await;
    assert_eq!(h.cameras.opened().len(), 1);
    // Another call starts with the camera off.
    let b = owner(2);
    h.start(b, KeyRole::Holder);
    assert!(!h.outputs(b).await.iter().any(|o| o.contains("Camera(")));
    h.engine.close().await;
    assert_eq!(h.cameras.open_now(), 0);
}
