//! A panic in the engine ends the call it was in, and nothing else.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// Panics where the test wants it.
#[derive(Debug, Default)]
struct Faulty {
    mute: AtomicBool,
    end: AtomicBool,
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
    let out = h.outputs(b).await;
    assert_eq!(out[out.len() - 2..], ENDED);
    audio.mute.store(false, Ordering::SeqCst);
    let c = owner(3);
    h.start(c, KeyRole::Holder);
    assert_eq!(h.outputs(c).await, CONNECTED);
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
    assert_eq!(h.outputs(b).await, CONNECTED);
    h.engine.close().await;
}
