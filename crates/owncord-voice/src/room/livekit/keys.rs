//! The key provider and the send slot: which frame key the room holds and
//! which one this client sends with.

use std::sync::{Mutex, PoisonError};

use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::prelude::Room;
use owncord_crypto::KeySlot;

/// livekit-client's external key provider: shared key, no ratchet, no
/// failure tolerance, default salt and PBKDF2 (section 9.4).
pub(super) fn key_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_window_size: 0,
        failure_tolerance: -1,
        ..KeyProviderOptions::default()
    }
}

/// The key ring index of `slot`, only when the provider's ring holds it:
/// the SDK aborts on an index outside its ring (G-021).
pub(super) fn ring_index(provider: &KeyProvider, slot: KeySlot) -> Option<i32> {
    let index = i32::from(slot.index());
    (index <= 1 && index < provider.key_ring_size()).then_some(index)
}

pub(super) fn set_key(provider: &KeyProvider, slot: KeySlot, material: &[u8]) -> bool {
    ring_index(provider, slot).is_some_and(|i| provider.set_shared_key(material.to_vec(), i))
}

/// The call's send slot. Storing it and putting it on this participant's
/// cryptors happen under one lock, so of the engine (a new slot), the
/// event forwarder (a track published) and a publish (its new sender), the
/// last to apply always applies the latest slot. The lock is never held
/// across an `.await`: applying is synchronous.
pub(super) struct SendSlot(Mutex<KeySlot>);

impl SendSlot {
    pub(super) fn new(slot: KeySlot) -> Self {
        Self(Mutex::new(slot))
    }

    /// Stores `new` (when given) and applies the current slot with `apply`,
    /// all under the lock.
    pub(super) fn apply(&self, new: Option<KeySlot>, apply: impl FnOnce(KeySlot)) {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(new) = new {
            *slot = new;
        }
        apply(*slot);
    }
}

/// livekit 0.13 has no sender key index (G-057): set it on this
/// participant's own cryptors.
pub(super) fn use_slot(room: &Room, provider: &KeyProvider, slot: KeySlot) {
    let Some(index) = ring_index(provider, slot) else {
        return;
    };
    let me = room.local_participant().identity();
    for ((identity, _), cryptor) in room.e2ee_manager().frame_cryptors() {
        if identity == me {
            cryptor.set_key_index(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    /// Two writers race on the send slot: the forwarder re-applies the
    /// current slot while the engine sets a new one. The engine's write
    /// waits for the forwarder's apply, so the new slot is applied last.
    #[test]
    fn the_send_slot_applied_last_is_the_latest() {
        use std::sync::mpsc::sync_channel;
        let slot = Arc::new(SendSlot::new(KeySlot::Zero));
        let applied = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = sync_channel::<()>(1);
        slot.apply(None, |current| {
            // Mid-apply, the engine sets slot 1 on another thread.
            let engine = std::thread::spawn({
                let (slot, applied) = (slot.clone(), applied.clone());
                move || {
                    slot.apply(Some(KeySlot::One), |s| applied.lock().unwrap().push(s));
                    let _ = done_tx.send(());
                }
            });
            // Without the lock the engine would apply first, and this
            // stale apply would land after it.
            assert!(
                done_rx.recv_timeout(Duration::from_millis(100)).is_err(),
                "the engine's write waits for this apply"
            );
            applied.lock().unwrap().push(current);
            drop(engine);
        });
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(*applied.lock().unwrap(), [KeySlot::Zero, KeySlot::One]);
    }
}
