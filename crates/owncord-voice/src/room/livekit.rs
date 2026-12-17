//! The LiveKit room (livekit =0.13.0, D-07). Room options and the key
//! provider follow the interop probe and the current client's native session
//! (J3vb/OwnCord `Client/src-tauri/src/native_voice/session.rs`, AGPL-3.0).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use livekit::DisconnectReason;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::prelude::{Room, RoomEvent, RoomOptions};
use owncord_crypto::KeySlot;
use secrecy::ExposeSecret;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{
    BoxFuture, JoinFailed, Joined, MediaRoom, ROOM_EVENT_CAPACITY, RoomConnector, RoomRequest,
    RoomSignal,
};

/// The longest a join may take, signalling retries included.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// The longest leaving a room may take.
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Joins LiveKit rooms through the pinned signalling clients.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LiveKitConnector;

impl RoomConnector for LiveKitConnector {
    fn clients_ready(&self) -> bool {
        owncord_transport::livekit_clients_ready()
    }

    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>> {
        Box::pin(async move {
            tokio::select! {
                joined = join(request) => return joined,
                () = cancel.cancelled() => {}
                () = tokio::time::sleep(CONNECT_TIMEOUT) => {}
            }
            // The join future is dropped: the SDK closes a room it made in a
            // task of its own that cannot be joined from here (G-214). The
            // close is bounded like ours, so this join stays counted until
            // that bound has passed.
            tokio::time::sleep(CLOSE_TIMEOUT).await;
            Err(JoinFailed)
        })
    }
}

/// livekit-client's external key provider: shared key, no ratchet, no
/// failure tolerance, default salt and PBKDF2 (section 9.4).
fn key_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_window_size: 0,
        failure_tolerance: -1,
        ..KeyProviderOptions::default()
    }
}

/// The key ring index of `slot`, only when the provider's ring holds it:
/// the SDK aborts on an index outside its ring (G-021).
fn ring_index(provider: &KeyProvider, slot: KeySlot) -> Option<i32> {
    let index = i32::from(slot.index());
    (index <= 1 && index < provider.key_ring_size()).then_some(index)
}

fn set_key(provider: &KeyProvider, slot: KeySlot, material: &[u8]) -> bool {
    ring_index(provider, slot).is_some_and(|i| provider.set_shared_key(material.to_vec(), i))
}

/// livekit 0.13 has no sender key index (G-057): set it on this
/// participant's own cryptors.
fn use_slot(room: &Room, provider: &KeyProvider, slot: KeySlot) {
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

async fn join(request: RoomRequest) -> Result<Joined, JoinFailed> {
    let RoomRequest {
        url,
        token,
        mut keys,
        send,
    } = request;
    // `with_shared_key` fills slot 0, so slot 0's key goes first.
    keys.sort_by_key(|k| k.slot.index());
    let (first, rest) = keys.split_first().ok_or(JoinFailed)?;
    let provider = KeyProvider::with_shared_key(key_options(), first.material.to_vec());
    if first.slot != KeySlot::Zero && !set_key(&provider, first.slot, &first.material) {
        return Err(JoinFailed);
    }
    for k in rest {
        if !set_key(&provider, k.slot, &k.material) {
            return Err(JoinFailed);
        }
    }
    drop(keys);

    let mut options = RoomOptions::default();
    options.single_peer_connection = false;
    // Frame E2EE only: `encryption` would also encrypt data channels, which
    // livekit-client's e2ee path does not speak (G-058).
    #[expect(deprecated, reason = "G-058: frame-only E2EE needs the `e2ee` field")]
    {
        options.e2ee = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: provider.clone(),
        });
    }
    let (room, events) = Room::connect(url.as_str(), token.0.expose_secret(), options)
        .await
        .map_err(|_| JoinFailed)?;
    room.e2ee_manager().set_enabled(true);
    let room = Arc::new(room);
    use_slot(&room, &provider, send);
    let send = Arc::new(AtomicU8::new(send.index()));
    let (tx, rx) = mpsc::channel(ROOM_EVENT_CAPACITY);
    let forward = tokio::spawn(forward(
        events,
        tx,
        room.clone(),
        provider.clone(),
        send.clone(),
    ));
    Ok(Joined {
        room: Box::new(LiveKitRoom {
            room,
            provider,
            send,
            forward: Some(forward),
        }),
        events: rx,
    })
}

/// Hands the room's connection events to the engine and keeps the send
/// slot on tracks published later.
async fn forward(
    mut events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
    tx: mpsc::Sender<RoomSignal>,
    room: Arc<Room>,
    provider: KeyProvider,
    send: Arc<AtomicU8>,
) {
    while let Some(event) = events.recv().await {
        let signal = match event {
            RoomEvent::Reconnecting => RoomSignal::Reconnecting,
            RoomEvent::Reconnected => RoomSignal::Reconnected,
            RoomEvent::Disconnected { reason } => classify(reason),
            RoomEvent::LocalTrackPublished { .. } => {
                let slot = KeySlot::try_from(send.load(Ordering::Acquire)).unwrap_or(KeySlot::Zero);
                use_slot(&room, &provider, slot);
                continue;
            }
            _ => continue,
        };
        if tx.send(signal).await.is_err() {
            return;
        }
    }
}

fn classify(reason: DisconnectReason) -> RoomSignal {
    match reason {
        DisconnectReason::DuplicateIdentity
        | DisconnectReason::ParticipantRemoved
        | DisconnectReason::RoomDeleted
        | DisconnectReason::RoomClosed => RoomSignal::Removed,
        _ => RoomSignal::Lost,
    }
}

struct LiveKitRoom {
    room: Arc<Room>,
    provider: KeyProvider,
    send: Arc<AtomicU8>,
    forward: Option<JoinHandle<()>>,
}

impl MediaRoom for LiveKitRoom {
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        set_key(&self.provider, slot, material)
    }

    fn send_with(&self, slot: KeySlot) {
        self.send.store(slot.index(), Ordering::Release);
        use_slot(&self.room, &self.provider, slot);
    }

    fn close(mut self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            if let Some(forward) = self.forward.take() {
                forward.abort();
                let _ = forward.await;
            }
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.room.close()).await;
        })
    }
}

impl Drop for LiveKitRoom {
    fn drop(&mut self) {
        if let Some(forward) = self.forward.take() {
            forward.abort();
        }
    }
}
