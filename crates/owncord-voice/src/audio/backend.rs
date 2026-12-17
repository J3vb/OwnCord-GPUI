//! The device seam: what the device thread needs from an audio host. The
//! cpal host implements it (`host.rs`); tests use a scripted one, since CI
//! machines have no audio device (section 12).

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use owncord_voice_api::{DeviceId, DeviceInfo};

/// A device callback for capture: interleaved f32 samples and the channel
/// count. Runs on the host's audio thread: no allocation, no lock.
pub(crate) type InputCallback = Box<dyn FnMut(&[f32], usize) + Send + 'static>;

/// A device callback for playout: fill interleaved f32 `out`, `channels`
/// wide. Same rules.
pub(crate) type OutputCallback = Box<dyn FnMut(&mut [f32], usize) + Send + 'static>;

/// An open stream; dropping it stops and closes it.
pub(crate) type OpenStream = Box<dyn Any>;

/// Capture or playout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Input,
    Output,
}

/// Why a host call failed (logged, never shown: it can name devices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackendError(pub(crate) String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An audio host. Lives on the device thread only.
pub(crate) trait Backend {
    /// The devices of `direction` now, the default first and each once.
    fn list(&mut self, direction: Direction) -> Result<Vec<DeviceInfo>, BackendError>;

    /// Opens a 48 kHz capture stream on `id` that calls `data`; `failed` is
    /// set when the host reports the stream broken (unplugged, server gone).
    fn open_input(
        &mut self,
        id: &DeviceId,
        data: InputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError>;

    /// Opens a 48 kHz playout stream on `id`, the same way.
    fn open_output(
        &mut self,
        id: &DeviceId,
        data: OutputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError>;
}

/// Builds the host on the device thread (cpal hosts may not move threads).
pub(crate) type BackendFactory = Box<dyn FnOnce() -> Box<dyn Backend> + Send>;
