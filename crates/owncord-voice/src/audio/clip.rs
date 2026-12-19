//! Playout for audio clips in messages (D-156): one 48 kHz stream on the
//! default output device, on its own thread and apart from the call, so a
//! clip plays with or without one. The caller's fill runs in the device
//! callback, under the same rules as the call's (no lock, no allocation).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use super::backend::{Backend, Direction, StreamHealth};
use super::host::CpalHost;

/// How often the clip thread checks the stream's health.
const HEALTH_EVERY: Duration = Duration::from_millis(250);

/// A clip's fill: interleaved f32 `out` and its channel count.
pub type ClipFill = Box<dyn FnMut(&mut [f32], usize) + Send + 'static>;

/// A clip's output stream; dropping it stops the sound and closes the
/// device on the clip thread.
#[derive(Debug)]
pub struct ClipOutput {
    failed: Arc<AtomicBool>,
    _stop: SyncSender<()>,
}

impl ClipOutput {
    /// Opens the default output and runs `fill` (interleaved f32 and the
    /// channel count, at [`SAMPLE_RATE`](super::SAMPLE_RATE)) until this is
    /// dropped. Returns at once: a device that does not open, or a stream
    /// that stops, shows up as [`failed`](Self::failed).
    pub fn start(fill: ClipFill) -> Self {
        let failed = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = sync_channel::<()>(1);
        let flag = Arc::clone(&failed);
        let spawned = std::thread::Builder::new()
            .name("oc-clip".into())
            .spawn(move || {
                let mut host = CpalHost::new();
                let health = Arc::new(StreamHealth::default());
                let device = host
                    .list(Direction::Output)
                    .ok()
                    .and_then(|devices| devices.into_iter().next());
                let stream = device.and_then(|d| {
                    host.open_output(&d.id, fill, Arc::clone(&health))
                        .map_err(|e| {
                            tracing::warn!(target: "owncord_voice", error = %e, "clip output did not open");
                        })
                        .ok()
                });
                let Some(stream) = stream else {
                    flag.store(true, Ordering::Release);
                    return;
                };
                while stopped.recv_timeout(HEALTH_EVERY) == Err(RecvTimeoutError::Timeout) {
                    if health.failed() {
                        flag.store(true, Ordering::Release);
                        break;
                    }
                }
                drop(stream);
            });
        if spawned.is_err() {
            failed.store(true, Ordering::Release);
        }
        Self {
            failed,
            _stop: stop,
        }
    }

    /// The device did not open, or its stream stopped.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}
