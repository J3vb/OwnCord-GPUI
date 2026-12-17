//! Per-join ECDH keys and room-key offers (wrap and unwrap, layouts v1..v3).
//!
//! Ported from J3vb/OwnCord (AGPL-3.0) `Client/src/lib/net/e2eeCrypto.ts`
//! (`wrapRoomKey`, `unwrapRoomKey`, `encodeOfferHeader`, `parseOfferHeader`,
//! `deriveWrappingKey`, `boundInfo`) and `Client/src/lib/net/keyPlacement.ts`.
//!
//! Offer blob: `header || AES-256-GCM(room key) || tag`, the header being the
//! GCM additional data:
//!
//! | version | header |
//! | --- | --- |
//! | v1 `0x01` | `version, epoch u64 BE` (slot 0, used at once) |
//! | v2 `0x02` | `version, epoch u64 BE, slot u8, flags u8` (bit 0: stage) |
//! | v3 `0x03` | as v2; the wrapping key also binds sender and recipient ids |
//!
//! Wrapping key: ECDH P-256 -> HKDF-SHA256 (salt `owncord-voice-e2ee-v1`,
//! info `room-key-wrap`, or for v3 `owncord-room-key-wrap-v3 || sender u64 BE
//! || recipient u64 BE`).
//!
//! The current client still unwraps the pre-epoch headerless layout for
//! holders on builds older than any supported release; every supported
//! client sends a header, so this crate refuses it (no epoch means no
//! rollback check).

use std::fmt;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, ECDH_P256, PrivateKey, UnparsedPublicKey};
use aws_lc_rs::hkdf::{HKDF_SHA256, Salt};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use owncord_proto::UserId;
use zeroize::Zeroizing;

use crate::identity::POINT_BYTES;
use crate::{CryptoError, encoding};

const HKDF_SALT: &[u8] = b"owncord-voice-e2ee-v1";
const HKDF_INFO_V1: &[u8] = b"room-key-wrap";
const HKDF_INFO_V3_LABEL: &[u8] = b"owncord-room-key-wrap-v3";
const HEADER_V1: usize = 9;
const HEADER_V2: usize = 11;
const FLAG_STAGE: u8 = 0x01;
const TAG_BYTES: usize = 16;

/// Bytes in a room key.
pub const ROOM_KEY_BYTES: usize = 32;

/// A room key: the secret every participant's frames are encrypted with.
pub struct RoomKey(Zeroizing<[u8; ROOM_KEY_BYTES]>);

impl RoomKey {
    /// A new random room key (holder only).
    pub fn generate() -> Result<Self, CryptoError> {
        let mut key = Zeroizing::new([0u8; ROOM_KEY_BYTES]);
        SystemRandom::new()
            .fill(key.as_mut())
            .map_err(|_| CryptoError::Rng)?;
        Ok(Self(key))
    }

    /// The bytes LiveKit's key provider gets: the UTF-8 of the padded base64
    /// text, never the raw key, because livekit-client derives the frame key
    /// from that text (G-018).
    pub fn frame_key_material(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(encoding::encode(self.0.as_ref()).into_bytes())
    }

    /// Constant-time comparison.
    pub fn same_as(&self, other: &Self) -> bool {
        aws_lc_rs::constant_time::verify_slices_are_equal(self.0.as_ref(), other.0.as_ref()).is_ok()
    }
}

impl fmt::Debug for RoomKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RoomKey([redacted])")
    }
}

/// One of the two key slots a receiver holds while a rotation switches over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeySlot {
    /// Slot 0 (every pre-slot client uses only this one).
    Zero,
    /// Slot 1.
    One,
}

impl KeySlot {
    /// The key index LiveKit's key provider uses.
    pub const fn index(self) -> u8 {
        match self {
            Self::Zero => 0,
            Self::One => 1,
        }
    }

    /// The other slot.
    pub const fn other(self) -> Self {
        match self {
            Self::Zero => Self::One,
            Self::One => Self::Zero,
        }
    }
}

impl TryFrom<u8> for KeySlot {
    type Error = CryptoError;
    fn try_from(v: u8) -> Result<Self, CryptoError> {
        match v {
            0 => Ok(Self::Zero),
            1 => Ok(Self::One),
            _ => Err(CryptoError::BadPlacement),
        }
    }
}

/// Where a room key goes, and whether it is staged there (decrypt only;
/// sending switches about 2 s later) or sent with at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Placement {
    /// The slot.
    pub slot: KeySlot,
    /// Staged rather than used at once.
    pub stage: bool,
}

impl Placement {
    /// Slot 0, used at once: what a v1 offer means.
    pub const LEGACY: Self = Self {
        slot: KeySlot::Zero,
        stage: false,
    };
}

/// A room-key epoch, `0..=2^53 - 1` (the current client stores it as a JS
/// number).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(u64);

impl Epoch {
    /// The largest epoch.
    pub const MAX: u64 = (1 << 53) - 1;
    /// The first epoch.
    pub const ZERO: Self = Self(0);

    /// An epoch, if in range.
    pub const fn new(v: u64) -> Option<Self> {
        if v <= Self::MAX { Some(Self(v)) } else { None }
    }

    /// The value.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The next epoch, if in range.
    pub const fn next(self) -> Option<Self> {
        Self::new(self.0 + 1)
    }
}

/// The offer layout a peer gets, from the capabilities it announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OfferVersion {
    /// Epoch only; slot 0, used at once.
    V1,
    /// Epoch, slot and stage flag.
    V2,
    /// As v2, bound to sender and recipient.
    V3,
}

impl OfferVersion {
    /// `bound_offers` gets v3, else `key_slots` gets v2, else v1.
    pub const fn for_peer(key_slots: bool, bound_offers: bool) -> Self {
        if bound_offers {
            Self::V3
        } else if key_slots {
            Self::V2
        } else {
            Self::V1
        }
    }

    const fn byte(self) -> u8 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }
}

/// Who an offer goes from and to; v3 mixes both ids into the wrapping key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Binding {
    sender: UserId,
    recipient: UserId,
}

/// A user id as the current client can hold it (a JS safe integer): larger
/// ids cannot appear in a signature or v3 binding it can check.
pub(crate) fn js_safe(user: UserId) -> Result<i64, CryptoError> {
    let id = user.get();
    if id as u64 <= Epoch::MAX {
        Ok(id)
    } else {
        Err(CryptoError::BadFormat)
    }
}

/// A peer's ephemeral key whose announce signature verified for that peer,
/// made only by [`crate::verify_announce`]. Offers are wrapped for and
/// opened from a `VerifiedPeer` only, so the key an offer is opened with is
/// always the announced key of the user it claims to come from.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedPeer {
    user: UserId,
    key: EphemeralPublic,
}

impl VerifiedPeer {
    pub(crate) fn new(user: UserId, key: EphemeralPublic) -> Self {
        Self { user, key }
    }

    /// The peer.
    pub fn user(&self) -> UserId {
        self.user
    }

    /// The peer's announced ECDH key.
    pub fn key(&self) -> &EphemeralPublic {
        &self.key
    }
}

impl fmt::Debug for VerifiedPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedPeer")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// A validated ECDH public key (uncompressed P-256 point), as announced.
#[derive(Clone, PartialEq, Eq)]
pub struct EphemeralPublic([u8; POINT_BYTES]);

impl EphemeralPublic {
    /// Parses base64 of an uncompressed point that lies on the curve.
    pub fn from_base64(text: &str) -> Result<Self, CryptoError> {
        let raw = encoding::decode_array::<POINT_BYTES>(text)?;
        if raw[0] != 0x04 {
            return Err(CryptoError::BadFormat);
        }
        agreement::ParsedPublicKey::try_from(&UnparsedPublicKey::new(&ECDH_P256, raw))
            .map_err(|_| CryptoError::BadFormat)?;
        Ok(Self(raw))
    }

    /// Standard padded base64.
    pub fn to_base64(&self) -> String {
        encoding::encode(&self.0)
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for EphemeralPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EphemeralPublic")
    }
}

/// An offer as sent in `voice_e2ee_offer` (base64 texts; not secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedOffer {
    /// `encrypted_key`: header and ciphertext.
    pub encrypted_key: String,
    /// `iv`: the 12-byte GCM nonce.
    pub iv: String,
}

/// An opened offer.
#[derive(Debug)]
pub struct Unwrapped {
    /// The room key.
    pub room_key: RoomKey,
    /// The holder's epoch for it.
    pub epoch: Epoch,
    /// Where it goes ([`Placement::LEGACY`] for v1).
    pub placement: Placement,
    /// The layout it came in.
    pub version: OfferVersion,
}

/// This join's ECDH key. One per join attempt (section 9.4), reusable for
/// every peer of that join; the private scalar is wiped when dropped.
pub struct EphemeralKey {
    key: PrivateKey,
    public: EphemeralPublic,
}

impl EphemeralKey {
    /// A new random key.
    pub fn generate() -> Result<Self, CryptoError> {
        let key = PrivateKey::generate(&ECDH_P256).map_err(|_| CryptoError::Rng)?;
        Self::from_key(key)
    }

    /// A key from a 32-byte big-endian scalar (golden vectors only).
    #[cfg(test)]
    pub(crate) fn from_scalar(d: &[u8]) -> Result<Self, CryptoError> {
        Self::from_key(
            PrivateKey::from_private_key(&ECDH_P256, d).map_err(|_| CryptoError::BadFormat)?,
        )
    }

    fn from_key(key: PrivateKey) -> Result<Self, CryptoError> {
        let public = key
            .compute_public_key()
            .map_err(|_| CryptoError::Internal)?;
        let raw = public
            .as_ref()
            .try_into()
            .map_err(|_| CryptoError::Internal)?;
        Ok(Self {
            key,
            public: EphemeralPublic(raw),
        })
    }

    /// The public half, announced to the room.
    pub fn public(&self) -> &EphemeralPublic {
        &self.public
    }

    fn wrapping_key(
        &self,
        peer: &EphemeralPublic,
        bound: Option<Binding>,
    ) -> Result<LessSafeKey, CryptoError> {
        let mut info = Vec::with_capacity(HKDF_INFO_V3_LABEL.len() + 16);
        match bound {
            None => info.extend_from_slice(HKDF_INFO_V1),
            Some(b) => {
                info.extend_from_slice(HKDF_INFO_V3_LABEL);
                info.extend_from_slice(&js_safe(b.sender)?.to_be_bytes());
                info.extend_from_slice(&js_safe(b.recipient)?.to_be_bytes());
            }
        }
        let unbound = agreement::agree(
            &self.key,
            UnparsedPublicKey::new(&ECDH_P256, peer.as_bytes()),
            CryptoError::BadFormat,
            |secret| {
                let prk = Salt::new(HKDF_SHA256, HKDF_SALT).extract(secret);
                let info = [info.as_slice()];
                let okm = prk
                    .expand(&info, &AES_256_GCM)
                    .map_err(|_| CryptoError::Internal)?;
                Ok(UnboundKey::from(okm))
            },
        )?;
        Ok(LessSafeKey::new(unbound))
    }

    /// Wraps `room_key` for `peer` from `me`. A v1 offer can only carry
    /// [`Placement::LEGACY`].
    pub fn wrap(
        &self,
        peer: &VerifiedPeer,
        me: UserId,
        room_key: &RoomKey,
        epoch: Epoch,
        version: OfferVersion,
        placement: Placement,
    ) -> Result<WrappedOffer, CryptoError> {
        let binding = Binding {
            sender: me,
            recipient: peer.user,
        };
        let mut blob = Vec::with_capacity(HEADER_V2 + ROOM_KEY_BYTES + TAG_BYTES);
        blob.push(version.byte());
        blob.extend_from_slice(&epoch.get().to_be_bytes());
        if version == OfferVersion::V1 {
            if placement != Placement::LEGACY {
                return Err(CryptoError::BadPlacement);
            }
        } else {
            blob.push(placement.slot.index());
            blob.push(if placement.stage { FLAG_STAGE } else { 0 });
        }
        let header_len = blob.len();
        let key = self.wrapping_key(&peer.key, (version == OfferVersion::V3).then_some(binding))?;
        let mut iv = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut iv)
            .map_err(|_| CryptoError::Rng)?;
        let mut sealed = Zeroizing::new(room_key.0.to_vec());
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::from(&blob[..header_len]),
            &mut *sealed,
        )
        .map_err(|_| CryptoError::Internal)?;
        blob.extend_from_slice(&sealed);
        Ok(WrappedOffer {
            encrypted_key: encoding::encode(&blob),
            iv: encoding::encode(&iv),
        })
    }

    /// Opens an offer relayed as from `peer` to `me`, with every receive
    /// check of the current client: known layout, slot <= 1, no reserved
    /// flag, epoch in range, and for v3 the direction. An offer in a layout
    /// below `min_version` is refused: pass [`OfferVersion::V3`] for a peer
    /// that announced `bound_offers`, so an unbound offer (whose wrapping key
    /// is the same both ways) cannot be relayed back as coming from it.
    /// Epoch rollback is the caller's check: it needs per-peer state.
    pub fn unwrap(
        &self,
        peer: &VerifiedPeer,
        me: UserId,
        offer: &WrappedOffer,
        min_version: OfferVersion,
    ) -> Result<Unwrapped, CryptoError> {
        let binding = Binding {
            sender: peer.user,
            recipient: me,
        };
        let blob = encoding::decode(&offer.encrypted_key)?;
        let iv: [u8; NONCE_LEN] = encoding::decode_array(&offer.iv)?;
        let (version, header_len) = match blob.first() {
            Some(1) => (OfferVersion::V1, HEADER_V1),
            Some(2) => (OfferVersion::V2, HEADER_V2),
            Some(3) => (OfferVersion::V3, HEADER_V2),
            _ => return Err(CryptoError::UnknownOfferFormat),
        };
        if version < min_version {
            return Err(CryptoError::UnknownOfferFormat);
        }
        if blob.len() != header_len + ROOM_KEY_BYTES + TAG_BYTES {
            return Err(CryptoError::BadFormat);
        }
        let (header, body) = blob.split_at(header_len);
        let mut epoch_bytes = [0u8; 8];
        epoch_bytes.copy_from_slice(&header[1..9]);
        let epoch = Epoch::new(u64::from_be_bytes(epoch_bytes)).ok_or(CryptoError::EpochRange)?;
        let placement = if header_len == HEADER_V2 {
            if header[10] & !FLAG_STAGE != 0 {
                return Err(CryptoError::BadPlacement);
            }
            Placement {
                slot: KeySlot::try_from(header[9])?,
                stage: header[10] & FLAG_STAGE != 0,
            }
        } else {
            Placement::LEGACY
        };
        let key = self.wrapping_key(&peer.key, (version == OfferVersion::V3).then_some(binding))?;
        let mut data = Zeroizing::new(body.to_vec());
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(iv),
                Aad::from(header),
                &mut data,
            )
            .map_err(|_| CryptoError::OpenFailed)?;
        let mut room_key = Zeroizing::new([0u8; ROOM_KEY_BYTES]);
        room_key.copy_from_slice(plain);
        Ok(Unwrapped {
            room_key: RoomKey(room_key),
            epoch,
            placement,
            version,
        })
    }
}

impl fmt::Debug for EphemeralKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EphemeralKey([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const V1: OfferVersion = OfferVersion::V1;
    const V2: OfferVersion = OfferVersion::V2;
    const V3: OfferVersion = OfferVersion::V3;

    fn uid(id: i64) -> UserId {
        UserId::new(id).unwrap()
    }

    /// A peer as if its announce verified (unit tests only).
    fn peer(id: i64, key: &EphemeralKey) -> VerifiedPeer {
        VerifiedPeer::new(uid(id), key.public().clone())
    }

    fn keys() -> (EphemeralKey, EphemeralKey, RoomKey) {
        (
            EphemeralKey::generate().unwrap(),
            EphemeralKey::generate().unwrap(),
            RoomKey::generate().unwrap(),
        )
    }

    fn staged(slot: KeySlot) -> Placement {
        Placement { slot, stage: true }
    }

    fn tamper(offer: &WrappedOffer, at: usize, xor: u8) -> WrappedOffer {
        let mut blob = encoding::decode(&offer.encrypted_key).unwrap();
        blob[at] ^= xor;
        WrappedOffer {
            encrypted_key: encoding::encode(&blob),
            iv: offer.iv.clone(),
        }
    }

    #[test]
    fn every_header_byte_is_authenticated_or_checked() {
        let (a, b, key) = keys();
        let offer = a
            .wrap(
                &peer(4, &b),
                uid(3),
                &key,
                Epoch::new(9).unwrap(),
                V3,
                staged(KeySlot::One),
            )
            .unwrap();
        let open = |o: &WrappedOffer| b.unwrap(&peer(3, &a), uid(4), o, V1);
        assert!(open(&offer).is_ok());
        for at in 0..HEADER_V2 {
            assert!(open(&tamper(&offer, at, 0x01)).is_err(), "byte {at}");
        }
        assert_eq!(
            open(&tamper(&offer, 9, 0x03)).unwrap_err(),
            CryptoError::BadPlacement
        );
        assert_eq!(
            open(&tamper(&offer, 10, 0x02)).unwrap_err(),
            CryptoError::BadPlacement
        );
        assert_eq!(
            open(&tamper(&offer, 0, 0x07)).unwrap_err(),
            CryptoError::UnknownOfferFormat
        );
        assert_eq!(
            open(&tamper(&offer, 20, 0x01)).unwrap_err(),
            CryptoError::OpenFailed
        );
    }

    #[test]
    fn v3_opens_only_in_its_direction() {
        let (a, b, key) = keys();
        let offer = a
            .wrap(
                &peer(4, &b),
                uid(3),
                &key,
                Epoch::ZERO,
                V3,
                Placement::LEGACY,
            )
            .unwrap();
        // Relayed back to the sender as if the recipient had made it.
        assert_eq!(
            a.unwrap(&peer(4, &b), uid(3), &offer, V1).unwrap_err(),
            CryptoError::OpenFailed
        );
        // Relayed as coming from someone else with the same key.
        assert_eq!(
            b.unwrap(&peer(5, &a), uid(4), &offer, V1).unwrap_err(),
            CryptoError::OpenFailed
        );
    }

    #[test]
    fn unbound_offers_are_refused_from_a_peer_that_binds() {
        let (a, b, key) = keys();
        for v in [V1, V2] {
            let offer = a
                .wrap(
                    &peer(4, &b),
                    uid(3),
                    &key,
                    Epoch::ZERO,
                    v,
                    Placement::LEGACY,
                )
                .unwrap();
            // Unbound: the same wrapping key both ways, so it also opens
            // relayed back to its maker...
            assert!(a.unwrap(&peer(4, &b), uid(3), &offer, V1).is_ok());
            // ...unless the claimed sender announced bound offers.
            assert_eq!(
                a.unwrap(&peer(4, &b), uid(3), &offer, V3).unwrap_err(),
                CryptoError::UnknownOfferFormat
            );
        }
        assert_eq!(
            a.wrap(
                &peer(4, &b),
                uid(3),
                &key,
                Epoch::ZERO,
                V1,
                staged(KeySlot::Zero)
            )
            .unwrap_err(),
            CryptoError::BadPlacement
        );
    }

    #[test]
    fn refuses_headerless_out_of_range_epochs_and_ids() {
        let (a, b, key) = keys();
        let offer = a
            .wrap(
                &peer(4, &b),
                uid(3),
                &key,
                Epoch::ZERO,
                V2,
                Placement::LEGACY,
            )
            .unwrap();
        let open = |o: &WrappedOffer| b.unwrap(&peer(3, &a), uid(4), o, V1);
        let blob = encoding::decode(&offer.encrypted_key).unwrap();
        let headerless = WrappedOffer {
            encrypted_key: encoding::encode(&blob[HEADER_V2..]),
            iv: offer.iv.clone(),
        };
        assert!(open(&headerless).is_err());
        let mut big = blob.clone();
        big[2] = 0x20; // epoch 2^53
        let big = WrappedOffer {
            encrypted_key: encoding::encode(&big),
            iv: offer.iv.clone(),
        };
        assert_eq!(open(&big).unwrap_err(), CryptoError::EpochRange);
        assert_eq!(Epoch::new(Epoch::MAX).and_then(Epoch::next), None);
        let too_big = 1i64 << 53;
        assert_eq!(
            a.wrap(
                &peer(too_big, &b),
                uid(3),
                &key,
                Epoch::ZERO,
                V3,
                Placement::LEGACY
            )
            .unwrap_err(),
            CryptoError::BadFormat
        );
    }

    #[test]
    fn ephemeral_public_must_be_on_the_curve() {
        let k = EphemeralKey::generate().unwrap();
        let mut raw = encoding::decode(&k.public().to_base64()).unwrap();
        assert!(EphemeralPublic::from_base64(&encoding::encode(&raw)).is_ok());
        raw[40] ^= 0x10;
        assert_eq!(
            EphemeralPublic::from_base64(&encoding::encode(&raw)).unwrap_err(),
            CryptoError::BadFormat
        );
        assert_eq!(format!("{k:?}"), "EphemeralKey([redacted])");
        assert_eq!(
            format!("{:?}", RoomKey::generate().unwrap()),
            "RoomKey([redacted])"
        );
    }

    fn version() -> impl Strategy<Value = OfferVersion> {
        prop_oneof![Just(V1), Just(V2), Just(V3)]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn round_trips(
            v in version(),
            epoch in 0..=Epoch::MAX,
            slot in any::<bool>(),
            stage in any::<bool>(),
            s in 1..=(Epoch::MAX as i64),
            r in 1..=(Epoch::MAX as i64),
        ) {
            let (a, b, key) = keys();
            let p = if v == V1 {
                Placement::LEGACY
            } else {
                Placement { slot: if slot { KeySlot::One } else { KeySlot::Zero }, stage }
            };
            let e = Epoch::new(epoch).unwrap();
            let offer = a.wrap(&peer(r, &b), uid(s), &key, e, v, p).unwrap();
            let got = b.unwrap(&peer(s, &a), uid(r), &offer, v).unwrap();
            prop_assert!(got.room_key.same_as(&key));
            prop_assert_eq!((got.epoch, got.placement, got.version), (e, p, v));
        }
    }
}
