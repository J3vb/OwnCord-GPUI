//! How long to wait before the next dial or gap resume.

use std::time::Duration;

/// Reconnect backoff: exponential with full jitter between the floor and
/// `min(cap, base * 2^failures)` (section 4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    base: Duration,
    cap: Duration,
    failures: u32,
}

impl Backoff {
    /// A backoff with no failures.
    pub fn new(base: Duration, cap: Duration) -> Self {
        Self {
            base,
            cap,
            failures: 0,
        }
    }

    /// Failures counted.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Counts a failure and returns the delay before the next dial.
    pub fn fail(&mut self, rng: &mut fastrand::Rng) -> Duration {
        let shift = self.failures.min(16);
        self.failures = self.failures.saturating_add(1);
        let ceiling = self
            .base
            .saturating_mul(1_u32 << shift)
            .min(self.cap)
            .max(self.base);
        jitter(rng, self.base, ceiling)
    }

    /// The connection stayed healthy long enough: start over.
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

/// A uniform duration in `[lo, hi]`.
pub fn jitter(rng: &mut fastrand::Rng, lo: Duration, hi: Duration) -> Duration {
    if hi <= lo {
        return lo;
    }
    let lo_ms = u64::try_from(lo.as_millis()).unwrap_or(u64::MAX);
    let hi_ms = u64::try_from(hi.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(rng.u64(lo_ms..=hi_ms))
}

/// The delay before a gap resume for the `streak`-th gap (1-based): 1-5 s,
/// then 5-15 s, then 15-30 s, in units of `unit` (section 4.5).
pub fn gap_delay(rng: &mut fastrand::Rng, streak: u32, unit: Duration) -> Duration {
    let (lo, hi) = match streak {
        0 | 1 => (1, 5),
        2 => (5, 15),
        _ => (15, 30),
    };
    jitter(rng, unit.saturating_mul(lo), unit.saturating_mul(hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn gap_delays_follow_the_streak() {
        let mut rng = fastrand::Rng::with_seed(1);
        let u = Duration::from_secs(1);
        for _ in 0..100 {
            let a = gap_delay(&mut rng, 1, u);
            assert!(a >= Duration::from_secs(1) && a <= Duration::from_secs(5));
            let b = gap_delay(&mut rng, 2, u);
            assert!(b >= Duration::from_secs(5) && b <= Duration::from_secs(15));
            let c = gap_delay(&mut rng, 7, u);
            assert!(c >= Duration::from_secs(15) && c <= Duration::from_secs(30));
        }
    }

    proptest! {
        #[test]
        fn backoff_stays_within_bounds(seed in any::<u64>(), n in 1_u32..64) {
            let mut rng = fastrand::Rng::with_seed(seed);
            let base = Duration::from_secs(1);
            let cap = Duration::from_secs(30);
            let mut b = Backoff::new(base, cap);
            for i in 0..n {
                let d = b.fail(&mut rng);
                prop_assert!(d >= base && d <= cap, "{d:?}");
                let ceiling = base.saturating_mul(1_u32 << i.min(16)).min(cap);
                prop_assert!(d <= ceiling.max(base));
            }
            b.reset();
            prop_assert_eq!(b.failures(), 0);
        }
    }
}
