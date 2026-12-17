//! The media room of one join attempt, behind a small trait so the engine's
//! state handling runs in tests without a LiveKit server (section 12).

mod livekit;
mod url;

use std::future::Future;
use std::pin::Pin;

use owncord_crypto::KeySlot;
use owncord_voice_api::VoiceToken;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub(crate) use self::livekit::LiveKitConnector;
pub(crate) use self::url::signal_url;

/// A boxed future the engine can hold in its task set.
pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Capacity of a room's event queue to the engine.
pub(crate) const ROOM_EVENT_CAPACITY: usize = 32;

/// What a room reports about its media connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoomSignal {
    /// The SDK is restoring the media connection.
    Reconnecting,
    /// The SDK restored it.
    Reconnected,
    /// The connection ended and the SDK gave up: the room may be joined
    /// again with a new room.
    Lost,
    /// The media server removed this participant (another join with the
    /// same identity, removed, room deleted): no rejoin.
    Removed,
}

/// One frame key for one slot.
pub(crate) struct SlotKey {
    pub(crate) slot: KeySlot,
    pub(crate) material: Zeroizing<Vec<u8>>,
}

/// Everything a join needs. `keys` holds every key the call has (at least
/// one); `send` is the slot to send with.
pub(crate) struct RoomRequest {
    pub(crate) url: ::url::Url,
    pub(crate) token: VoiceToken,
    pub(crate) keys: Vec<SlotKey>,
    pub(crate) send: KeySlot,
}

/// A joined room and its events. The receiver ends when the room is gone.
pub(crate) struct Joined {
    pub(crate) room: Box<dyn MediaRoom>,
    pub(crate) events: mpsc::Receiver<RoomSignal>,
}

/// A join that did not complete (the detail stays out: SDK errors can carry
/// the URL, whose query holds the access token).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JoinFailed;

/// Makes rooms. One per engine.
pub(crate) trait RoomConnector: Send + Sync + 'static {
    /// Whether the pinned signalling clients are the registered ones
    /// (`owncord_transport::livekit_clients_ready`). Checked before every
    /// join; a join is refused without them.
    fn clients_ready(&self) -> bool;

    /// Joins a room with E2EE on. The future is bounded in time and ends
    /// soon after `cancel` fires. A join that ends without returning its
    /// room waits a while for that room's close, which usually covers it
    /// (G-214); a shorter while when `stop` fired too (the engine is
    /// closing within the shutdown budget).
    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
        stop: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>>;
}

/// A joined room. Key calls are synchronous and quick.
pub(crate) trait MediaRoom: Send + Sync + 'static {
    /// Puts `material` in `slot` of the key provider. `false` when the SDK
    /// refused it.
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool;

    /// Sends with the key in `slot` from now on, also for tracks published
    /// later.
    fn send_with(&self, slot: KeySlot);

    /// Leaves the room and ends its tasks. Bounded in time. The room stays
    /// with its owner meanwhile, so a close that is dropped half-way can be
    /// started again.
    fn close(&self) -> BoxFuture<()>;
}
