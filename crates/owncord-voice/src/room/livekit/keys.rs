//! The key provider and the send slot: which frame key the room holds and
//! which one this client sends with.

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

/// Sends everything of this client with the key in `slot`: what is published
/// now, and later, also by the SDK itself after a reconnect. The patched SDK
/// has the sender key index that livekit 0.13 lacks (G-057); it goes by the
/// local tracks, never by an id the server gave.
pub(super) fn use_slot(room: &Room, provider: &KeyProvider, slot: KeySlot) {
    if let Some(index) = ring_index(provider, slot) {
        room.e2ee_manager().set_send_key_index(index);
    }
}
