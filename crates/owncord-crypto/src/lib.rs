//! `owncord-crypto` (L0).
//!
//! Owns: Voice E2EE primitives: ECDSA P-256 identity (P1363 signatures), ECDH
//! P-256 with a reusable per-join key, HKDF, AES-256-GCM offer wrap v1..v3,
//! safety numbers, identity pin sets, sealing of local files, `Secret<T>` re-
//! exports.
//!
//! Never: No network, no keychain access, no LiveKit types.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Design: section
//! 7.4 (E2E-1..5) and 9.4.
//!
//! Byte-compatible with the current client. Ported from J3vb/OwnCord
//! (AGPL-3.0) `Client/src/lib/net/e2eeCrypto.ts`,
//! `Client/src/lib/net/keyPlacement.ts` and
//! `Client/src/lib/net/identityPins.ts`; `testdata/vectors.json` is made by
//! those files themselves (`testdata/gen-vectors.mjs`).
//!
//! Every type that holds private key material wipes it on drop (the
//! aws-lc-rs keys free through `OPENSSL_cleanse`; room keys and exported
//! identity keys are `Zeroizing`) and prints as `[redacted]` in `Debug`
//! (E2E-4).

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

mod digest;
mod encoding;
mod error;
mod exchange;
mod identity;
mod pins;
mod sealed;

pub use digest::sha256_hex;
pub use error::CryptoError;
pub use exchange::{
    EphemeralKey, EphemeralPublic, Epoch, KeySlot, OfferVersion, Placement, ROOM_KEY_BYTES,
    RoomKey, Unwrapped, VerifiedPeer, WrappedOffer,
};
pub use identity::{
    AnnounceSignature, IdentityKey, IdentityPublicKey, SafetyNumber, verify_announce,
};
pub use pins::{MAX_PINS_PER_USER, PinOutcome, PinSet};
pub use sealed::FileKey;

#[cfg(test)]
mod golden;
