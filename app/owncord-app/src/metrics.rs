//! Measurement hooks (spike plan B1, B1c, B7): a frame counter and the start
//! mark. Counters are plain atomics, read by the measurement example and
//! the tests; nothing here allocates or logs per frame.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static FRAMES: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static FIRST_CHANNEL_LIST: OnceLock<Duration> = OnceLock::new();
static FIRST_FRAME: OnceLock<Duration> = OnceLock::new();
static CHANNEL_LIST_SEEN: AtomicBool = AtomicBool::new(false);

/// Marks process start; the first call wins. `main` calls it first thing.
pub fn mark_start() {
    let _ = START.get_or_init(Instant::now);
}

/// Time since [`mark_start`] (zero before it).
pub fn since_start() -> Duration {
    START.get().map_or(Duration::ZERO, Instant::elapsed)
}

/// Counts one drawn frame of the main window (its root rendered).
pub fn count_frame() {
    if FRAMES.fetch_add(1, Ordering::Relaxed) == 0 {
        let _ = FIRST_FRAME.set(since_start());
    }
}

/// Time from process start to the first frame (B1c).
pub fn first_frame() -> Option<Duration> {
    FIRST_FRAME.get().copied()
}

/// Frames drawn so far.
pub fn frames() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// Records the first frame that shows a channel list (B1).
pub fn channel_list_drawn() {
    if CHANNEL_LIST_SEEN.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(start) = START.get() {
        let took = start.elapsed();
        let _ = FIRST_CHANNEL_LIST.set(took);
        tracing::info!(ms = took.as_millis(), "first channel list drawn");
    }
}

/// Time from process start to the first channel list, once drawn.
pub fn first_channel_list() -> Option<Duration> {
    FIRST_CHANNEL_LIST.get().copied()
}
