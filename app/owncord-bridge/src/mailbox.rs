//! `Mailbox<K, V>`: latest-value slots for media-rate signals only (video
//! frames, audio levels, voice stats; section 3.2). Nothing that comes from
//! the server rides a mailbox.
//!
//! Protocol, per slot: the producer stores the value, then sets the dirty
//! flag, and wakes the consumer when the flag was clear; the consumer
//! clears the flag, then takes the value. A value stored after the clear
//! either is taken by that take or leaves the flag set for the next turn,
//! so the last value of a burst is never lost. The `loom` model in the
//! tests checks every interleaving of this protocol.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

/// The slot protocol, written once and compiled twice: with `std` types
/// for the crate and with `loom` types for the model check.
macro_rules! define_slot {
    () => {
        /// One latest-value slot.
        #[derive(Debug)]
        pub(crate) struct Slot<V> {
            value: Mutex<Option<V>>,
            dirty: AtomicBool,
        }

        impl<V> Slot<V> {
            pub(crate) fn new() -> Self {
                Self {
                    value: Mutex::new(None),
                    dirty: AtomicBool::new(false),
                }
            }

            /// Stores `v`; returns `true` when the consumer must be woken.
            pub(crate) fn post(&self, v: V) -> bool {
                *self
                    .value
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(v);
                !self.dirty.swap(true, Ordering::AcqRel)
            }

            /// Takes the value if the slot is dirty.
            pub(crate) fn take(&self) -> Option<V> {
                if !self.dirty.swap(false, Ordering::AcqRel) {
                    return None;
                }
                self.value
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
            }
        }
    };
}

mod std_slot {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    define_slot!();
}

#[cfg(test)]
mod loom_slot {
    use loom::sync::Mutex;
    use loom::sync::atomic::{AtomicBool, Ordering};
    define_slot!();
}

use std_slot::Slot;

type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// A set of latest-value slots keyed by `K`.
pub struct Mailbox<K, V> {
    slots: Mutex<HashMap<K, Arc<Slot<V>>>>,
    wake: WakeFn,
}

impl<K, V> std::fmt::Debug for Mailbox<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailbox").finish_non_exhaustive()
    }
}

/// The producer side of one slot.
pub struct MailboxSender<V> {
    slot: Arc<Slot<V>>,
    wake: WakeFn,
}

impl<V> std::fmt::Debug for MailboxSender<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailboxSender").finish_non_exhaustive()
    }
}

impl<V> Clone for MailboxSender<V> {
    fn clone(&self) -> Self {
        Self {
            slot: Arc::clone(&self.slot),
            wake: Arc::clone(&self.wake),
        }
    }
}

impl<V> MailboxSender<V> {
    /// Replaces the slot's value (overwrite; the consumer sees the latest).
    /// Never blocks beyond the slot's short lock.
    pub fn post(&self, value: V) {
        if self.slot.post(value) {
            (self.wake)();
        }
    }
}

impl<K: Eq + Hash + Clone, V> Mailbox<K, V> {
    /// A mailbox whose producers call `wake` when a slot turns dirty.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            wake: Arc::new(wake),
        }
    }

    /// The sender for `key` (the slot is created on first use).
    pub fn sender(&self, key: K) -> MailboxSender<V> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = Arc::clone(slots.entry(key).or_insert_with(|| Arc::new(Slot::new())));
        MailboxSender {
            slot,
            wake: Arc::clone(&self.wake),
        }
    }

    /// Drops the slot of `key`; senders still held post into nothing.
    pub fn remove(&self, key: &K) {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    /// The consumer: hands every dirty slot's latest value to `f`.
    pub fn drain(&self, mut f: impl FnMut(&K, V)) {
        let slots: Vec<(K, Arc<Slot<V>>)> = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(k, s)| (k.clone(), Arc::clone(s)))
            .collect();
        for (k, s) in slots {
            if let Some(v) = s.take() {
                f(&k, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn latest_value_wins_and_wakes_once_per_burst() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = Arc::clone(&wakes);
        let mb: Mailbox<u8, u32> = Mailbox::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        let tx = mb.sender(1);
        for v in 0..100 {
            tx.post(v);
        }
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let mut got = Vec::new();
        mb.drain(|k, v| got.push((*k, v)));
        assert_eq!(got, [(1, 99)]);
        mb.drain(|_, _| panic!("nothing new"));
        tx.post(5);
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }

    /// Every interleaving of two producer posts against a concurrent
    /// consumer take: the final value is always delivered, and a consumer
    /// woken after the last post finds it.
    #[test]
    fn loom_last_value_is_never_lost() {
        loom::model(|| {
            let slot = loom::sync::Arc::new(loom_slot::Slot::new());
            let woken = loom::sync::Arc::new(loom::sync::atomic::AtomicUsize::new(0));
            let (s, w) = (slot.clone(), woken.clone());
            let producer = loom::thread::spawn(move || {
                for v in [1u32, 2] {
                    if s.post(v) {
                        w.fetch_add(1, loom::sync::atomic::Ordering::SeqCst);
                    }
                }
            });
            let first = slot.take();
            producer.join().unwrap();
            let last = slot.take();
            // The final value 2 arrives in exactly one of the takes, and a
            // take after the producer finished never sees an older value.
            let delivered: Vec<u32> = [first, last].into_iter().flatten().collect();
            assert_eq!(delivered.last(), Some(&2));
            assert!(woken.load(loom::sync::atomic::Ordering::SeqCst) >= 1);
            assert!(slot.take().is_none());
        });
    }
}
