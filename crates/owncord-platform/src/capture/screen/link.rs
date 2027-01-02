//! What the owner of a share and its thread tell each other.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Event, Shape};

/// Where a share's thread tells what happens.
pub(super) type Sink = Box<dyn FnMut(Event<'_>) + Send>;

/// What the owner of a share and its thread both hold.
#[cfg_attr(
    not(any(windows, target_os = "linux")),
    expect(dead_code, reason = "no backend here")
)]
pub(super) struct Link {
    /// Counts the thread's rounds in milliseconds since `made`.
    pub(super) alive: AtomicU64,
    pub(super) made: Instant,
    pub(super) bell: Bell,
    pub(super) wishes: std::sync::Mutex<Wishes>,
}

/// What the owner wants, newest only.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wishes {
    pub(super) stop: bool,
    pub(super) shape: Option<Shape>,
    pub(super) cursor: Option<bool>,
    pub(super) key: bool,
    pub(super) rest: bool,
    pub(super) preview: bool,
}

#[cfg_attr(
    not(any(windows, target_os = "linux")),
    expect(dead_code, reason = "no backend here")
)]
impl Link {
    pub(super) fn new() -> Self {
        Self {
            alive: AtomicU64::new(0),
            made: Instant::now(),
            bell: Bell::default(),
            wishes: std::sync::Mutex::default(),
        }
    }

    pub(super) fn wish(&self, set: impl FnOnce(&mut Wishes)) {
        set(&mut lock(&self.wishes));
        self.bell.ring();
    }

    /// The wishes now; a change and an asked keyframe are given once.
    pub(super) fn take(&self) -> Wishes {
        let mut wishes = lock(&self.wishes);
        let now = *wishes;
        wishes.shape = None;
        wishes.cursor = None;
        wishes.key = false;
        now
    }

    pub(super) fn stopped(&self) -> bool {
        lock(&self.wishes).stop
    }

    pub(super) fn alive(&self) {
        let now = u64::try_from(self.made.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.alive.store(now, Ordering::Relaxed);
    }
}

pub(super) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Wakes the share's thread.
#[derive(Default)]
pub(super) struct Bell {
    rung: std::sync::Mutex<bool>,
    wake: std::sync::Condvar,
}

/// Work that the share's thread waits for rings its bell.
#[cfg(target_os = "linux")]
impl std::task::Wake for Link {
    fn wake(self: std::sync::Arc<Self>) {
        self.bell.ring();
    }
}

impl Bell {
    pub(super) fn ring(&self) {
        *lock(&self.rung) = true;
        self.wake.notify_one();
    }

    #[cfg_attr(
        not(any(windows, target_os = "linux")),
        expect(dead_code, reason = "no backend here")
    )]
    pub(super) fn wait(&self, most: Duration) {
        let (mut rung, _) = self
            .wake
            .wait_timeout_while(lock(&self.rung), most, |rung| !*rung)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *rung = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Size;

    #[test]
    fn a_wish_is_taken_once_and_a_rest_stays() {
        let link = Link::new();
        let shape = Shape {
            max: Size {
                width: 1280,
                height: 720,
            },
            fps: 30,
            bitrate: 1,
        };
        link.wish(|w| {
            w.shape = Some(shape);
            w.key = true;
            w.rest = true;
        });
        let first = link.take();
        assert_eq!(
            (first.shape, first.key, first.rest),
            (Some(shape), true, true)
        );
        let second = link.take();
        assert_eq!((second.shape, second.key, second.rest), (None, false, true));
    }

    #[test]
    fn a_ring_before_the_wait_is_not_lost() {
        let bell = Bell::default();
        bell.ring();
        let start = Instant::now();
        bell.wait(Duration::from_secs(20));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
