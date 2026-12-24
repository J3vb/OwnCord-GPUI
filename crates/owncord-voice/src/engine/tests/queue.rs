//! The bounded directive queue.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

#[tokio::test]
async fn a_full_directive_queue_answers_busy_until_the_engine_drains() {
    let h = Harness::new();
    // The engine task has not run yet on this single-threaded runtime.
    for _ in 0..VOICE_QUEUE_CAPACITY {
        h.submit(VoiceDirective::SetDevices(DeviceSelection::default()));
    }
    assert_eq!(
        h.engine
            .submit(VoiceDirective::SetDevices(DeviceSelection::default())),
        Err(EngineBusy)
    );
    h.settle().await;
    assert_eq!(
        h.engine
            .submit(VoiceDirective::SetDevices(DeviceSelection::default())),
        Ok(())
    );
    h.engine.close().await;
}
