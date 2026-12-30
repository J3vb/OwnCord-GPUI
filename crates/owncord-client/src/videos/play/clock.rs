//! The clock of a video without sound.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::clips::{AudioStream, Fill, OUT_RATE};

/// Runs an output callback by the clock, without a device: for a video
/// without sound.
#[derive(Debug)]
pub struct SilentClock(Arc<AtomicBool>);

impl SilentClock {
    /// Frames for each call of the callback: a hundredth of a second.
    const FRAMES: usize = OUT_RATE as usize / 100;

    /// How far behind it may be before it goes on from now: the computer
    /// slept.
    const BEHIND: Duration = Duration::from_secs(1);

    /// Starts calling `fill`.
    pub fn start(mut fill: Fill) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let work = move || {
            let mut out = [0.; Self::FRAMES * 2];
            let (mut began, mut done) = (Instant::now(), 0_u32);
            while !stopped.load(Ordering::Acquire) {
                let due = Duration::from_millis(10) * done;
                let ahead = due.saturating_sub(began.elapsed());
                if ahead > Duration::ZERO {
                    std::thread::park_timeout(ahead);
                    continue;
                }
                if began.elapsed() > due + Self::BEHIND {
                    (began, done) = (Instant::now(), 0);
                }
                fill(&mut out, 2);
                done = done.saturating_add(1);
            }
        };
        let thread = std::thread::Builder::new().name("oc-video-clock".into());
        if let Err(error) = thread.spawn(work) {
            tracing::warn!(target: "owncord_client", %error, "no clock for a video");
        }
        Self(stop)
    }
}

impl Drop for SilentClock {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl AudioStream for SilentClock {
    fn failed(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// Edge case: the computer sleeps while a video without sound plays.
    #[test]
    fn a_clock_that_slept_does_not_catch_up() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let began = Instant::now();
        let _clock = SilentClock::start(Box::new(move |_, _| {
            if counted.fetch_add(1, Ordering::Relaxed) == 0 {
                owncord_testutil::nap(Duration::from_millis(1500));
            }
        }));
        owncord_testutil::nap(Duration::from_millis(1700));
        // All of them a hundredth of a second apart, but for the sleep.
        let most = (began.elapsed().as_millis() - 1500) / 10 + 2;
        assert!(calls.load(Ordering::Relaxed) as u128 <= most);
    }
}
