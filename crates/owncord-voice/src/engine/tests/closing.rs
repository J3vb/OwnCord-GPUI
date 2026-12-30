//! Ending the engine: rooms are left, also when a join hangs or the task
//! panics.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

#[tokio::test(start_paused = true)]
async fn audio_settings_and_the_watch_reach_the_audio_and_close_ends_it() {
    let script = Arc::new(Script::default());
    let h = Harness::with_script(script.clone(), FakeAudio::new(script));
    h.submit(VoiceDirective::SetProcessing(
        owncord_voice_api::AudioProcessing {
            input_volume: owncord_voice_api::PeerVolume::new(40),
            ..Default::default()
        },
    ));
    h.submit(VoiceDirective::PreviewMicrophone(MicPreview::Level));
    h.settle().await;
    assert_eq!(
        h.script.log(),
        [Log::Processing(40), Log::Preview(MicPreview::Level)]
    );
    h.engine.close().await;
    assert_eq!(h.script.log().last(), Some(&Log::Preview(MicPreview::Off)));
}

#[tokio::test(start_paused = true)]
async fn close_leaves_the_room_and_joins_a_join_that_still_finishes() {
    let h = Harness::new();
    h.start(owner(1), KeyRole::Holder);
    h.settle().await;
    let held = h.script.stubborn();
    h.start(owner(2), KeyRole::Holder);
    h.settle().await;
    let close = h.engine.close();
    held.send(true).unwrap();
    close.await;
    let log = h.script.log();
    assert!(log.contains(&Log::Close { room: 1 }));
    assert!(log.contains(&Log::Close { room: 2 }), "{log:?}");
    h.engine.close().await;
    assert_eq!(h.engine.submit(connect(owner(3), KeyRole::Holder)), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn close_cancels_a_hung_join_within_the_shutdown_budget() {
    let h = Harness::new();
    let _never = h.script.hold();
    h.start(owner(1), KeyRole::Holder);
    h.settle().await;
    tokio::time::timeout(Duration::from_secs(3), h.engine.close())
        .await
        .expect("close within the app's 3 s budget");
    assert!(h.script.log().contains(&Log::Cancelled { room: 1 }));
}

#[tokio::test(start_paused = true)]
async fn a_new_call_does_not_wait_for_the_hung_join_of_the_old_one() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), owner(2));
    let _never = h.script.hold();
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.start(b, KeyRole::Holder);
    assert_eq!(
        h.outputs(b).await,
        ["connecting", "announce", "connected:true"]
    );
    let log = h.script.log();
    let cancelled = log
        .iter()
        .position(|l| *l == Log::Cancelled { room: 1 })
        .unwrap();
    let joined = log
        .iter()
        .position(|l| matches!(l, Log::Join { room: 2, .. }))
        .unwrap();
    assert!(cancelled < joined, "{log:?}");
}

#[tokio::test(start_paused = true)]
async fn dropping_the_engine_closes_its_room() {
    let Harness { engine, script, .. } = Harness::new();
    engine.submit(connect(owner(1), KeyRole::Holder)).unwrap();
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    drop(engine);
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    assert_eq!(script.log().last(), Some(&Log::Close { room: 1 }));
}

/// Panics on a mute once armed (a call's start sets mute itself).
#[derive(Debug, Default)]
struct PanicOnMute(AtomicBool);

impl PanicOnMute {
    fn arm(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl AudioIo for PanicOnMute {
    fn devices(&self) -> Vec<owncord_voice_api::DeviceInfo> {
        Vec::new()
    }
    fn select(&self, _: &DeviceSelection) {}
    fn set_muted(&self, _: bool) {
        assert!(!self.0.load(Ordering::SeqCst), "audio device failure");
    }
    fn set_deafened(&self, _: bool) {}
    fn set_volume(&self, _: UserId, _: Sound, _: owncord_voice_api::PeerVolume) {}
}

#[tokio::test(start_paused = true)]
async fn a_panic_in_the_engine_task_still_closes_the_room() {
    let audio = Arc::new(PanicOnMute::default());
    let h = Harness::with_audio(audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    audio.arm();
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: true,
    });
    h.settle().await;
    assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_panic_while_a_close_is_in_flight_still_closes_that_room() {
    let audio = Arc::new(PanicOnMute::default());
    let h = Harness::with_audio(audio.clone());
    let (a, b) = (owner(1), owner(2));
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let slow = h.script.hold_close();
    h.start(b, KeyRole::Holder);
    h.settle().await;
    assert!(!h.script.log().contains(&Log::Close { room: 1 }));
    audio.arm();
    h.submit(VoiceDirective::SetMuted {
        owner: b,
        muted: true,
    });
    h.settle().await;
    slow.send(()).unwrap();
    h.settle().await;
    assert!(h.script.log().contains(&Log::Close { room: 1 }));
    h.engine.close().await;
}
