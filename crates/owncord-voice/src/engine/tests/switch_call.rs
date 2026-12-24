//! The user goes to another channel: its room does not wait for the one
//! before.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// A call in another channel than those of [`owner`].
fn elsewhere(attempt: u64) -> VoiceOwner {
    VoiceOwner {
        channel: ChannelId::new(11).unwrap(),
        ..owner(attempt)
    }
}

const CONNECTED: [&str; 3] = ["connecting", "announce", "connected:true"];

/// The join given up takes a while to end, and may still have made its room.
#[tokio::test(start_paused = true)]
async fn another_channel_does_not_wait_for_a_join_that_was_given_up() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), elsewhere(2));
    let first = h.script.stubborn();
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.start(b, KeyRole::Holder);
    assert_eq!(h.outputs(b).await, CONNECTED);
    assert_eq!(h.script.joins(), [1, 2]);
    first.send(true).unwrap();
    h.settle().await;
    assert!(h.script.log().contains(&Log::Close { room: 1 }));
    assert!(!h.script.log().contains(&Log::Close { room: 2 }));
    assert!(!h.outputs(a).await.contains(&"connected:true".to_owned()));
    h.engine.close().await;
}

/// Edge case: back to the first channel while its room still closes. That
/// one does wait, or the media server would drop one of the two.
#[tokio::test(start_paused = true)]
async fn only_the_same_channel_waits_for_a_room_that_closes() {
    let mut h = Harness::new();
    let (a, b, c) = (owner(1), elsewhere(2), owner(3));
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let slow = h.script.hold_close();
    h.start(b, KeyRole::Holder);
    assert_eq!(h.outputs(b).await, CONNECTED);
    h.start(c, KeyRole::Holder);
    assert_eq!(h.outputs(c).await, ["connecting", "announce"]);
    assert_eq!(h.script.joins(), [1, 2]);
    slow.send(()).unwrap();
    assert_eq!(h.outputs(c).await, ["connected:true"]);
    assert_eq!(h.script.joins(), [1, 2, 3]);
    h.engine.close().await;
}
