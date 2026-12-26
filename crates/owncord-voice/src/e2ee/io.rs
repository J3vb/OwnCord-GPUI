//! What the key machine is given and what it asks for.

use std::fmt;

use owncord_crypto::{CryptoError, EphemeralKey, KeySlot, RoomKey};
use owncord_proto::UserId;
use owncord_voice_api::{
    E2eeFailure, KeyRole, OutboundSignal, PeerAnnounce, PeerOffer, PeerSecurity,
};
use zeroize::Zeroizing;

/// Where ephemeral and room keys come from; tests substitute their own.
pub trait KeySource {
    /// A new per-join ECDH key.
    fn ephemeral(&mut self) -> Result<EphemeralKey, CryptoError>;
    /// A new room key.
    fn room_key(&mut self) -> Result<RoomKey, CryptoError>;
}

/// The system random source.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemKeys;

impl KeySource for SystemKeys {
    fn ephemeral(&mut self) -> Result<EphemeralKey, CryptoError> {
        EphemeralKey::generate()
    }

    fn room_key(&mut self) -> Result<RoomKey, CryptoError> {
        RoomKey::generate()
    }
}

/// The bytes the key provider gets for a room key (UTF-8 of its base64
/// text), wiped on drop and never printed.
pub struct FrameKey(pub(super) Zeroizing<Vec<u8>>);

impl FrameKey {
    /// The key bytes, for the key provider only.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for FrameKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FrameKey([redacted])")
    }
}

/// What happened, in the order the engine learned it.
#[derive(Debug, Clone)]
pub enum Input {
    /// This client started a join attempt: a fresh ephemeral key, all
    /// per-call state reset. `role` is `voice_token.is_key_holder`.
    JoinStarted {
        /// The initial role.
        role: KeyRole,
    },
    /// The server socket resumed while the call is held here.
    Resumed,
    /// A participant joined or changed state.
    PeerJoined(UserId),
    /// A participant left.
    PeerLeft(UserId),
    /// The full set of participants (this user may be in it).
    Roster(Vec<UserId>),
    /// A resync: the participants, their latest announces, and whether
    /// signals were lost.
    Resync {
        /// Everyone in the call.
        roster: Vec<UserId>,
        /// Their latest announces.
        announces: Vec<PeerAnnounce>,
        /// Signals may have been dropped.
        lost: bool,
    },
    /// A peer's announce.
    Announce(PeerAnnounce),
    /// A wrapped room key for this client.
    Offer(PeerOffer),
    /// The user changed `user`'s pins: check that peer's announce again.
    PinsChanged(UserId),
    /// These speak, and what arrives of them does not decrypt.
    NotDecrypted(Vec<UserId>),
    /// Timers due at the instant given with it.
    Tick,
    /// The call ended: forget every key.
    Ended,
}

/// What the engine must do, in order.
#[derive(Debug)]
pub enum Action {
    /// Send a frame on the server socket.
    Send(OutboundSignal),
    /// Put a key in `slot`; with `send`, also send with that slot from now.
    SetKey {
        /// The slot (0 or 1 by type).
        slot: KeySlot,
        /// The key bytes.
        material: FrameKey,
        /// Send with it at once (else received with only).
        send: bool,
    },
    /// Send with the key already in this slot.
    SendWith(KeySlot),
    /// Drop every key from the key provider.
    ClearKeys,
    /// A room key is in place, the first of this join or the one missed
    /// since [`Action::Unsecured`]: media may flow.
    Secured,
    /// Somebody who has the key left and no new one came: nothing is sent
    /// until it does.
    Unsecured,
    /// A peer's standing changed.
    Peer(PeerSecurity),
    /// A peer that had a standing left; it has none until it is checked
    /// again.
    PeerGone(UserId),
    /// An offer was refused (diagnostics only; the call goes on).
    Refused {
        /// The claimed sender.
        #[expect(dead_code, reason = "diagnostics: only Debug shows it")]
        from: UserId,
        /// Why.
        why: E2eeFailure,
    },
    /// The call cannot be secured: the engine leaves (E2E-5).
    Failed(E2eeFailure),
    /// The call cannot be secured because the key of whoever holds the
    /// call's is not trusted: the engine leaves.
    HolderRefused(PeerSecurity),
    /// The one whose key this client waits for does not answer; `None` when
    /// it no longer waits for anybody.
    WaitsFor(Option<UserId>),
}
