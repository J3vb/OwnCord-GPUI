//! A number that tells whether something is still as it was.

use std::sync::atomic::{AtomicU64, Ordering};

/// Another number after every change, and never one that another value had:
/// the lists of two servers trade places when the user goes to the other one,
/// and must not look the same then. Of two, the larger one is of the later
/// change. Zero is what nothing was put in yet.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(u64);

impl Revision {
    pub(crate) fn bump(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.0 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
}
