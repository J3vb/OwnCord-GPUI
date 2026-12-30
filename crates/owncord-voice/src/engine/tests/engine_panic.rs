//! A panic in the engine ends the call it was in, and nothing else.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::atomic::AtomicUsize;

use tokio::time::{Instant, sleep};

use super::super::task::FAILURE_PAUSE;
use super::share_screen::{SHARE, share};
use super::*;

/// Panics where the test wants it.
#[derive(Debug, Default)]
struct Faulty {
    mute: AtomicBool,
    end: AtomicBool,
    /// How often it was asked for the microphone's level, and panicked.
    watched: AtomicUsize,
}

impl AudioIo for Faulty {
    fn devices(&self) -> Vec<owncord_voice_api::DeviceInfo> {
        Vec::new()
    }
    fn select(&self, _: &DeviceSelection) {}
    fn set_muted(&self, _: bool) {
        assert!(!self.mute.load(Ordering::SeqCst), "audio device failure");
    }
    fn set_deafened(&self, _: bool) {}
    fn set_volume(&self, _: UserId, _: Sound, _: owncord_voice_api::PeerVolume) {}
    fn preview_microphone(&self, what: MicPreview) {
        let on = what != MicPreview::Off;
        self.watched.fetch_add(usize::from(on), Ordering::SeqCst);
        assert!(!on, "audio device failure");
    }
    fn end_call(&self) {
        assert!(!self.end.load(Ordering::SeqCst), "audio device failure");
    }
}

const CONNECTED: [&str; 3] = ["connecting", "announce", "connected:true"];
const ENDED: [&str; 2] = ["error:Connect", "disconnected:ConnectionLost"];

#[tokio::test(start_paused = true)]
async fn a_panic_ends_the_call_with_an_error_and_the_next_one_works() {
    let audio = Arc::new(Faulty::default());
    let mut h = Harness::with_audio(audio.clone());
    let (a, b) = (owner(1), owner(2));
    h.start(a, KeyRole::Holder);
    assert_eq!(h.outputs(a).await, CONNECTED);
    audio.mute.store(true, Ordering::SeqCst);
    let mute = |owner| VoiceDirective::SetMuted { owner, muted: true };
    h.submit(mute(a));
    assert_eq!(h.outputs(a).await, ENDED);
    assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));

    // While the fault lasts every call ends in the same way.
    h.start(b, KeyRole::Holder);
    sleep(FAILURE_PAUSE).await;
    let out = h.outputs(b).await;
    assert_eq!(out[out.len() - 2..], ENDED);
    audio.mute.store(false, Ordering::SeqCst);
    let c = owner(3);
    h.start(c, KeyRole::Holder);
    sleep(FAILURE_PAUSE).await;
    assert_eq!(h.outputs(c).await, CONNECTED);
    h.engine.close().await;
}

/// The join is over by then, so nothing keeps its channel.
#[tokio::test(start_paused = true)]
async fn a_panic_while_a_room_is_taken_in_leaves_the_channel_free() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), owner(2));
    h.script.keys_panic.store(true, Ordering::SeqCst);
    h.start(a, KeyRole::Holder);
    assert_eq!(h.outputs(a).await, [&CONNECTED[..2], &ENDED[..]].concat());
    h.script.keys_panic.store(false, Ordering::SeqCst);
    h.start(b, KeyRole::Holder);
    sleep(FAILURE_PAUSE).await;
    assert_eq!(h.outputs(b).await, CONNECTED);
    h.engine.close().await;
}

/// Edge case: the fault is in what ends a call.
#[tokio::test(start_paused = true)]
async fn a_panic_while_a_call_ends_is_told_too() {
    let audio = Arc::new(Faulty::default());
    let mut h = Harness::with_audio(audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    audio.end.store(true, Ordering::SeqCst);
    let reason = DisconnectReason::UserLeft;
    h.submit(VoiceDirective::Disconnect { owner: a, reason });
    assert_eq!(h.outputs(a).await, ENDED);
    assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
    audio.end.store(false, Ordering::SeqCst);
    let b = owner(2);
    h.start(b, KeyRole::Holder);
    sleep(FAILURE_PAUSE).await;
    assert_eq!(h.outputs(b).await, CONNECTED);
    h.engine.close().await;
}

/// Edge case: the call breaks half way through its end while its room is still
/// being joined. That join is given up, and the channel waits for it.
#[tokio::test(start_paused = true)]
async fn a_panic_while_a_call_ends_gives_up_the_join_that_runs() {
    for gives_up in [true, false] {
        let mut h = Harness::new();
        let (a, b) = (owner(1), owner(2));
        let held = if gives_up {
            h.script.hold()
        } else {
            h.script.stubborn()
        };
        h.start(a, KeyRole::Holder);
        share(&h, a, Some(SHARE));
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "ScreenShare(Starting)"]
        );
        h.screens.end_panics.store(true, Ordering::SeqCst);
        let reason = DisconnectReason::UserLeft;
        h.submit(VoiceDirective::Disconnect { owner: a, reason });
        assert_eq!(h.outputs(a).await, ENDED);
        h.start(b, KeyRole::Holder);
        sleep(FAILURE_PAUSE).await;
        h.settle().await;
        let rooms = |h: &Harness| {
            let mut log = h.script.log();
            log.retain(|l| {
                matches!(
                    l,
                    Log::Join { .. } | Log::Cancelled { .. } | Log::Close { .. }
                )
            });
            log
        };
        if !gives_up {
            assert_eq!(rooms(&h).len(), 1, "the first join still runs");
            held.send(true).unwrap();
            h.settle().await;
        }
        let first = if gives_up {
            Log::Cancelled { room: 1 }
        } else {
            Log::Close { room: 1 }
        };
        let log = rooms(&h);
        assert_eq!(log[1], first);
        assert!(matches!(log[2..], [Log::Join { room: 2, .. }]), "{log:?}");
        assert_eq!(h.outputs(b).await, CONNECTED);
        h.engine.close().await;
    }
}

/// Edge case: the fault shows at every turn, also without a call.
#[tokio::test(start_paused = true)]
async fn a_fault_that_lasts_does_not_keep_the_engine_busy() {
    let audio = Arc::new(Faulty::default());
    let h = Harness::with_audio(audio.clone());
    for _ in 0..5 {
        h.submit(VoiceDirective::PreviewMicrophone(MicPreview::Level));
    }
    let failures = || audio.watched.load(Ordering::SeqCst);
    h.settle().await;
    assert_eq!(failures(), 1);
    sleep(FAILURE_PAUSE * 2).await;
    h.settle().await;
    assert_eq!(failures(), 3);

    // Closing the app does not wait for it.
    let before = Instant::now();
    h.engine.close().await;
    assert_eq!(before.elapsed(), Duration::ZERO);
}
