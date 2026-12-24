//! What the E2EE of a call needs and tells: this device's identity, the
//! pinned peer keys, announces and offers as relayed, and how far a peer is
//! trusted.

use owncord_proto::UserId;
use secrecy::{ExposeSecret, SecretSlice};
use std::fmt;
use std::sync::Arc;

/// This device's voice identity key (PKCS#8 DER of an ECDSA P-256 key) for
/// one `{host}:{userId}` (KEY-6): a secret, redacted in `Debug`, exposed in
/// one place only. Cloning copies the `Arc`, never the bytes. The engine
/// parses it with `owncord-crypto`; this crate never looks inside.
#[derive(Clone)]
pub struct IdentitySecret(Arc<SecretSlice<u8>>);

impl IdentitySecret {
    /// Wraps the key bytes.
    pub fn new(pkcs8: SecretSlice<u8>) -> Self {
        Self(Arc::new(pkcs8))
    }

    /// The key bytes, for parsing only.
    pub fn expose_pkcs8(&self) -> &[u8] {
        self.0.expose_secret()
    }
}

impl fmt::Debug for IdentitySecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentitySecret([redacted])")
    }
}

/// A peer's stored identity pins as the pin file holds them: the text form
/// of `owncord_crypto::PinSet`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinRead {
    /// Nothing stored for this peer.
    Unpinned,
    /// The stored text.
    Pinned(Arc<str>),
    /// The store cannot be read: the engine fails closed and reports the
    /// peer as [`PeerTrust::StoreFailed`] (E2E-5).
    Unavailable,
}

/// The answer to [`PinBook::write`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinWrite {
    /// Accepted into the in-memory pin set (saving to disk follows; a failed
    /// save is reported by the client on its own path, never here).
    Stored,
    /// The stored pins are no longer `expected` (the user confirmed or
    /// removed a key meanwhile): read again, recompute, retry.
    Conflict,
    /// The store refused it: the engine reports the peer as
    /// [`PeerTrust::StoreFailed`], never as verified.
    Refused,
}

/// The identity pins of one server (`<data>/identity_pins.json`, scoped to
/// the host by the client). Both calls are quick and never block on I/O:
/// the client serves reads from memory and writes behind (E2E-2). The user's
/// own changes (confirm, remove) go through the same store, so the engine
/// writes with compare-and-swap.
pub trait PinBook: fmt::Debug + Send + Sync + 'static {
    /// The pins of `user`.
    fn read(&self, user: UserId) -> PinRead;
    /// Replaces the pins of `user` with `new` if they are still `expected`
    /// (`None`: still unpinned).
    fn write(&self, user: UserId, expected: Option<Arc<str>>, new: Arc<str>) -> PinWrite;
}

/// What the engine needs to run E2EE for one call: who this client is, the
/// key it signs announces with, and where peer pins live. The client checks
/// that the key parses, matches the key sent in `auth` and that `me` is the
/// session's user before it accepts it.
#[derive(Debug, Clone)]
pub struct CallSecurity {
    /// The signed-in user (announce signatures and v3 offers bind it).
    pub me: UserId,
    /// This device's identity key.
    pub identity: IdentitySecret,
    /// This server's peer pins.
    pub pins: Arc<dyn PinBook>,
}

/// A peer's E2EE announce as relayed by the server (`voice_e2ee_announce`).
/// Key material stays base64 text here; `owncord-crypto` parses and verifies
/// it inside the engine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerAnnounce {
    /// The announcing user.
    pub user: UserId,
    /// Ephemeral ECDH public key (base64).
    pub public_key: Arc<str>,
    /// Identity signature over the key (base64, P1363).
    pub signature: Arc<str>,
    /// The announcing device's identity key, when sent.
    pub identity_public_key: Option<Arc<str>>,
    /// Decodable video codecs; empty means `vp8`, `h264`.
    pub video_decode: Vec<Arc<str>>,
    /// The peer holds two key slots.
    pub key_slots: bool,
    /// The peer unwraps v3 offers.
    pub bound_offers: bool,
}

/// A wrapped room key relayed to this client (`voice_e2ee_offer`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerOffer {
    /// The sender (the key holder, if honest).
    pub from: UserId,
    /// Wrapped key (base64).
    pub encrypted_key: Arc<str>,
    /// GCM IV (base64).
    pub iv: Arc<str>,
}

/// How far a peer's announce is trusted (shown next to the peer; never
/// "verified" without a pinned key and a good signature, E2E-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PeerTrust {
    /// The signature verified against a pinned key the user has confirmed
    /// (or that was pinned on first sight). A pinned key still waiting for
    /// confirmation stays [`PeerTrust::NewDevice`], in every call.
    Verified,
    /// The signature verified against a key seen for the first time for
    /// this peer, now pinned (trust on first use).
    FirstSight,
    /// The signature verified against a new key of an already pinned peer:
    /// another of their devices, pinned and waiting for the user to confirm.
    NewDevice,
    /// The announce did not verify (bad signature, malformed, or no
    /// identity key): no key is exchanged with this peer.
    Unverified,
    /// The signature verified against a new key, but the peer already has
    /// five pinned keys: no key is exchanged until the user confirms this
    /// key (which replaces the oldest) after comparing safety numbers.
    Blocked,
    /// The pin store could not be read or written: no key is exchanged.
    StoreFailed,
}

/// A peer's E2EE standing, sent when it changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerSecurity {
    /// The peer.
    pub user: UserId,
    /// Trust in the peer's current announce.
    pub trust: PeerTrust,
    /// The safety number (`"AB12 CD34 ..."`) of the key the peer announced
    /// with, when it parsed (for `Blocked`, the new key to compare).
    pub safety_number: Option<Arc<str>>,
    /// The public identity key (base64) `safety_number` belongs to: what a
    /// user who compared the number confirms. Set exactly when it is.
    pub key: Option<Arc<str>>,
}

/// What kind of E2EE failure happened (mirrors `owncord-crypto`'s error
/// kinds without depending on that crate, section 2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum E2eeFailure {
    /// Malformed key material or offer.
    BadFormat,
    /// An announce signature did not verify.
    BadSignature,
    /// A peer's identity key is not pinned or exceeds the pin set.
    UnpinnedKey,
    /// An offer's epoch went backwards.
    EpochRollback,
    /// A v3 offer's sender/recipient binding did not match.
    Binding,
    /// No room key: nothing is published (fail closed, E2E-5).
    NoRoomKey,
}
