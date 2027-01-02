//! The device seam: what the device thread needs from an audio host. The
//! cpal host implements it (`host.rs`); tests use a scripted one, since CI
//! machines have no audio device (section 12).

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use owncord_voice_api::{DeviceId, DeviceInfo};

/// A device callback for capture: interleaved f32 samples and the channel
/// count. Runs on the host's audio thread: no allocation, no lock.
pub(crate) type InputCallback = Box<dyn FnMut(&[f32], usize) + Send + 'static>;

/// A device callback for playout: fill interleaved f32 `out`, `channels`
/// wide. Same rules.
pub(crate) type OutputCallback = Box<dyn FnMut(&mut [f32], usize) + Send + 'static>;

/// Builds the capture callback once the stream's rate is known: the host
/// opens capture at the device's own rate, and the callback's consumer
/// converts it to 48 kHz.
pub(crate) type InputFactory<'a> = &'a mut dyn FnMut(u32) -> Result<InputCallback, BackendError>;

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

/// What a stream error means for the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The stream runs on (an underrun or overrun, a priority the OS did
    /// not grant, a format change the host absorbed): counted, not acted on.
    Glitch,
    /// The stream stopped for good: the device thread reopens it.
    Fatal,
}

/// A stream's error callback reports here; the device thread reads it.
/// Atomics only: the error callback never locks, allocates or logs.
#[derive(Debug, Default)]
pub(crate) struct StreamHealth {
    failed: AtomicBool,
    refused: AtomicBool,
    glitches: AtomicU64,
}

impl StreamHealth {
    /// Records one stream error.
    pub(crate) fn report(&self, fault: Fault) {
        match fault {
            Fault::Glitch => {
                self.glitches.fetch_add(1, Ordering::Relaxed);
            }
            Fault::Fatal => self.failed.store(true, Ordering::Release),
        }
    }

    /// The stream did not open because the system keeps the device away from
    /// the app.
    pub(crate) fn refuse(&self) {
        self.refused.store(true, Ordering::Release);
    }

    /// See [`Self::refuse`].
    pub(crate) fn refused(&self) -> bool {
        self.refused.load(Ordering::Acquire)
    }

    /// The stream stopped for good.
    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// Glitches since the stream opened.
    pub(crate) fn glitches(&self) -> u64 {
        self.glitches.load(Ordering::Relaxed)
    }
}

/// An audio host. Lives on the device thread only.
pub(crate) trait Backend {
    /// The devices of `direction` now, the default first and each once.
    fn list(&mut self, direction: Direction) -> Result<Vec<DeviceInfo>, BackendError>;

    /// Whether the host's connection to the sound server was replaced since
    /// the last call: every stream opened before that is dead, and a device
    /// that failed may work again.
    fn renewed(&mut self) -> bool {
        false
    }

    /// Whether the user is being asked for the microphone: a capture stream
    /// has to wait for the answer. Makes the system ask when nobody did.
    fn asking(&mut self) -> bool {
        false
    }

    /// Opens a capture stream on `id` at the device's own rate (48 kHz when
    /// offered) and calls `data` with that rate for the callback. Stream
    /// errors are reported to `health`.
    fn open_input(
        &mut self,
        id: &DeviceId,
        data: InputFactory<'_>,
        health: Arc<StreamHealth>,
    ) -> Result<OpenStream, BackendError>;

    /// Opens a 48 kHz playout stream on `id`; errors go to `health`.
    fn open_output(
        &mut self,
        id: &DeviceId,
        data: OutputCallback,
        health: Arc<StreamHealth>,
    ) -> Result<OpenStream, BackendError>;
}

/// Builds the host on the device thread (cpal hosts may not move threads);
/// called again when that thread has to be replaced.
pub(crate) type BackendFactory = Arc<dyn Fn() -> Box<dyn Backend> + Send + Sync>;
