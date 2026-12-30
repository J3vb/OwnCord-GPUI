//! How far one download is, and whether it was stopped.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// One download's progress, shared with whoever shows it and may stop it.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    /// Set once, by the first of [`Progress::stop`] and [`Progress::finish`]:
    /// a download is either stopped or takes its place on disk, never both.
    settled: AtomicBool,
    stopped: AtomicBool,
}

impl Progress {
    /// Bytes on disk so far.
    #[must_use]
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// Counts `bytes` more as written.
    pub fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Stops the download. False when it is too late: the file is already
    /// being put in its place.
    pub fn stop(&self) -> bool {
        let first = !self.settled.swap(true, Ordering::SeqCst);
        if first {
            self.stopped.store(true, Ordering::SeqCst);
        }
        first
    }

    /// Whether [`Progress::stop`] stopped it.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Claims the right to put the finished file in its place. False when the
    /// download was stopped first.
    #[must_use]
    pub fn finish(&self) -> bool {
        !self.settled.swap(true, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_of_stopping_and_finishing_wins() {
        let stopped = Progress::default();
        assert!(stopped.stop());
        assert!(!stopped.finish());
        assert!(stopped.stopped());
        let finished = Progress::default();
        assert!(finished.finish());
        assert!(!finished.stop());
        assert!(!finished.stopped());
    }
}
