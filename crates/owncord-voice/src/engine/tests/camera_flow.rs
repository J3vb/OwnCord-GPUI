//! Whether the camera's pictures go out, for the diagnostics.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use livekit::webrtc::stats::QualityLimitationReason;

use super::super::task::STATS_EVERY;
use super::camera::{on_air, switch};
use super::*;
use crate::room::{Layer, Sending, SentCopy};

/// The camera has sent `frames` pictures.
fn sent(h: &Harness, frames: u64) {
    let size = PictureSize {
        width: 1280,
        height: 720,
    };
    let sending = Sending {
        layer: Layer::Largest,
        size,
        fps: 30,
        target: 0,
        targets: 0,
        encoding: Duration::ZERO,
        held_back: QualityLimitationReason::None,
        encoder: None,
        hardware: false,
        copies: vec![SentCopy {
            rid: String::new(),
            wanted: true,
            size,
            fps: 30,
            frames,
        }],
    };
    *h.script.own_stream.lock().unwrap() = Some(StreamCounters {
        id: "camera".into(),
        sending: Some(sending),
        ..StreamCounters::default()
    });
}

/// What the next reading of the call's counters says of the camera.
async fn told(h: &mut Harness, owner: VoiceOwner) -> Vec<&'static str> {
    tokio::time::sleep(STATS_EVERY).await;
    h.outputs(owner)
        .await
        .iter()
        .filter_map(|told| {
            ["Stalled", "Resumed"]
                .into_iter()
                .find(|what| told.starts_with(&format!("CameraFlow({what}")))
        })
        .collect()
}

/// Nothing on the screen shows how the camera goes: it is watched all the
/// same, also after a rejoin, and not once it is off.
#[tokio::test(start_paused = true)]
async fn a_camera_that_stops_sending_is_told() {
    let (mut h, a) = on_air().await;
    sent(&h, 60);
    assert_eq!(told(&mut h, a).await, [""; 0]);
    assert_eq!(told(&mut h, a).await, ["Stalled"]);
    assert_eq!(told(&mut h, a).await, [""; 0], "said once");
    sent(&h, 61);
    assert_eq!(told(&mut h, a).await, ["Resumed"]);
    switch(&h, a, false);
    h.settle().await;
    let reads = h.script.stream_reads.load(Ordering::SeqCst);
    assert_eq!(told(&mut h, a).await, [""; 0]);
    assert_eq!(told(&mut h, a).await, [""; 0]);
    assert_eq!(h.script.stream_reads.load(Ordering::SeqCst), reads);
    h.engine.close().await;
}
