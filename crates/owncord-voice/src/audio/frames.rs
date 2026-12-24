//! Audio format, timing constants and the 10 ms framer.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/playout.rs`
//! and `Client/src-tauri/src/native_voice/capture.rs` (AGPL-3.0): the same
//! constants, and the capture framer rebuilt on a fixed array so it never
//! allocates in a device callback (section 3.1).

use std::time::Duration;

/// Playout, every ring after the capture resampler and the published track
/// run at 48 kHz.
pub const SAMPLE_RATE: u32 = 48_000;

/// One 10 ms mono frame: the unit `NativeAudioSource` takes unbuffered,
/// and the unit APM and RNNoise work in.
pub const FRAME: usize = SAMPLE_RATE as usize / 100;

/// A peer's ring starts (or restarts after running dry) only once it holds
/// this much, so the 10 ms pushes and the device's larger pulls do not
/// alternate between sound and silence.
pub const PRIME: usize = SAMPLE_RATE as usize * 30 / 1000;

/// A ring that outgrows this (the device stood still for a while) drops its
/// oldest audio back to [`PRIME`].
pub const MAX_QUEUED: usize = SAMPLE_RATE as usize * 200 / 1000;

/// The latency trim: a ring still holding more than [`PRIME`] plus one
/// device period (at least [`FRAME`]) after every pull, for this long without a break, has kept
/// a backlog a stall left behind, so its oldest audio is dropped back to
/// [`PRIME`]. Slow on purpose: a burst of network jitter must not cost
/// audio, a backlog that persists costs mouth-to-ear delay.
pub const TRIM_AFTER: usize = SAMPLE_RATE as usize * 2;

/// The playout device period asked for: 20 ms.
pub const PERIOD_FRAMES: u32 = SAMPLE_RATE / 50;

/// The capacity of one peer's ring. Above [`MAX_QUEUED`] so the mixer, not
/// the writer, decides what is dropped while a device plays; a full ring
/// (no device playing) drops the newest audio.
pub const PEER_RING: usize = MAX_QUEUED + SAMPLE_RATE as usize * 50 / 1000;

/// The capacity of the ring that carries what the output callback played to
/// the echo canceller: more than any device period between two captured
/// frames. While no microphone runs it stays full and the newest is dropped.
pub const PLAYED_RING: usize = MAX_QUEUED;

/// The most of one device pull mixed at once (100 ms); a larger pull is
/// mixed in pieces, so the mix buffer is allocated when the stream is
/// built, never in its callback.
pub const MIX_FRAMES: usize = SAMPLE_RATE as usize / 10;

/// How often the device thread checks whether a stream died.
pub const CHECK_EVERY: Duration = Duration::from_millis(250);

/// How often the device thread lists devices again, follows a moved
/// default device and returns to a pinned device that came back.
pub const FOLLOW_EVERY: Duration = Duration::from_secs(2);

/// How long opening a stream may take on backends that honour it, and how
/// long a microphone may take to send its first sound after that.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// A float sample (-1 to 1) as i16, clamped.
pub fn to_i16(s: f32) -> i16 {
    clamp_i16(s * 32768.0)
}

/// A float in the 16-bit range as i16, clamped.
#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped to the i16 range first"
)]
pub fn clamp_i16(v: f32) -> i16 {
    v.clamp(-32768.0, 32767.0) as i16
}

/// Collects mono samples into whole 10 ms frames in a fixed buffer.
#[derive(Debug)]
pub struct Framer {
    buf: [i16; FRAME],
    len: usize,
}

impl Default for Framer {
    fn default() -> Self {
        Self {
            buf: [0; FRAME],
            len: 0,
        }
    }
}

impl Framer {
    /// Adds `samples`; `frame` is called with each frame as it completes.
    pub fn push(
        &mut self,
        samples: impl IntoIterator<Item = i16>,
        mut frame: impl FnMut(&[i16; FRAME]),
    ) {
        for s in samples {
            if let Some(slot) = self.buf.get_mut(self.len) {
                *slot = s;
            }
            self.len += 1;
            if self.len == FRAME {
                frame(&self.buf);
                self.len = 0;
            }
        }
    }

    /// Samples waiting for the rest of their frame.
    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.len
    }
}
