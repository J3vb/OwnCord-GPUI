//! Behaviours ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/e2eePeerState.test.ts`, `e2eeOffer.test.ts`,
//! `e2eeEpoch.test.ts`, `e2eeWorker.test.ts` and `e2eeIdentity.test.ts`, plus
//! multi-client scripts and properties.

mod common;
mod joins;
mod leaves;
mod network;
mod offers;
mod properties;
mod resume;
mod rotation;
mod slots;
mod trust;
mod waiting;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::Ordering;

use owncord_crypto::{
    CryptoError, EphemeralKey, IdentityPublicKey, KeySlot, OfferVersion, PinSet, RoomKey,
    Unwrapped, VerifiedPeer, WrappedOffer, verify_announce,
};
use owncord_voice_api::{
    IdentitySecret, MemoryPinBook, OutboundSignal, PeerAnnounce, PeerOffer, PeerTrust, PinRead,
    PinWrite,
};
use proptest::prelude::*;
use secrecy::SecretSlice;

use super::*;

use self::common::*;
