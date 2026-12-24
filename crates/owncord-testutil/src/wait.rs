//! Waiting in tests. Real time is right only where another thread or process
//! does the work; everything on tokio's clock uses `start_paused`.

use std::time::{Duration, Instant};

/// Far above what the slowest CI machine needs, below the runner's 120 s.
const LIMIT: Duration = Duration::from_secs(30);
const STEP: Duration = Duration::from_millis(5);

/// Blocks for all of `d`. `std::thread::park_timeout` may return at once
/// (G-663): a test that then checks that nothing happened passes for nothing.
#[expect(
    clippy::disallowed_methods,
    reason = "a test's own thread; banned for the app's threads"
)]
pub fn nap(d: Duration) {
    std::thread::sleep(d);
}

/// Blocks until `cond` holds, for what another thread does.
///
/// # Panics
///
/// When it does not hold within 30 seconds.
pub fn until_blocking(what: &str, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(start.elapsed() < LIMIT, "timed out waiting for {what}");
        nap(STEP);
    }
}

/// Waits until `cond` holds, for what another task does.
///
/// # Panics
///
/// When it does not hold within 30 seconds.
pub async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(start.elapsed() < LIMIT, "timed out waiting for {what}");
        tokio::time::sleep(STEP).await;
    }
}

/// Waits until `cond` holds and then sees that it still does for `d`: a cap
/// that is reached and not passed.
///
/// # Panics
///
/// When it does not hold within 30 seconds, or stops holding within `d`.
pub async fn until_and_stays(what: &str, d: Duration, mut cond: impl FnMut() -> bool) {
    until(what, &mut cond).await;
    let start = Instant::now();
    while start.elapsed() < d {
        assert!(cond(), "{what}: no longer after {:?}", start.elapsed());
        tokio::time::sleep(STEP).await;
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn a_nap_takes_its_time_after_an_unpark() {
        std::thread::current().unpark();
        let start = Instant::now();
        nap(Duration::from_millis(20));
        assert!(start.elapsed() >= Duration::from_millis(20));
    }

    #[tokio::test]
    #[should_panic = "at most two: no longer"]
    async fn a_cap_that_is_passed_later_is_noticed() {
        let n = AtomicU32::new(0);
        let more = || n.fetch_add(1, Ordering::Relaxed) == 1;
        until_and_stays("at most two", Duration::from_secs(5), more).await;
    }
}
