// OwnCord voice E2EE, ported in its simplest complete form.
// Ported from J3vb/OwnCord (AGPL-3.0):
//   Client/src/lib/net/e2eeCrypto.ts (keys, announce signature, offer wrap/unwrap)
//   Client/src/features/voice/e2eeAnnounce.ts, e2eeOffer.ts (holder/peer rules)
//   Client/src/features/voice/slotKeyProvider.ts, e2eeWorker.ts (two key slots)
//
// Crypto: aws-lc-rs only (architecture E2E-1). The per-join ECDH key is an
// `agreement::PrivateKey`, which can agree with every peer (ring's ephemeral
// key cannot, G-019).

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use aws_lc_rs::agreement::{self, PrivateKey, UnparsedPublicKey, ECDH_P256};
use aws_lc_rs::hkdf::{Salt, HKDF_SHA256};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::signature::{
    self, EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING,
};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

pub const HKDF_SALT: &[u8] = b"owncord-voice-e2ee-v1";
pub const HKDF_INFO_V1: &[u8] = b"room-key-wrap";
pub const HKDF_INFO_V3_LABEL: &[u8] = b"owncord-room-key-wrap-v3";
pub const ANNOUNCE_DOMAIN: &[u8] = b"owncord-voice-e2ee-announce-v1";
pub const ROOM_KEY_BYTES: usize = 32;
const FLAG_STAGE: u8 = 0x01;

/// Where a room key goes: key slot 0 or 1, and whether it is staged
/// (receive only, sending switches about 2 s later).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub slot: u8,
    pub stage: bool,
}

/// Offer layout version a peer gets, from what it announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferVersion {
    V1,
    V2,
    V3,
}

impl OfferVersion {
    pub fn for_peer(key_slots: bool, bound_offers: bool) -> Self {
        if bound_offers {
            OfferVersion::V3
        } else if key_slots {
            OfferVersion::V2
        } else {
            OfferVersion::V1
        }
    }
}

#[derive(Debug)]
pub struct Unwrapped {
    pub room_key: [u8; ROOM_KEY_BYTES],
    /// None for the pre-epoch 48-byte blob.
    pub epoch: Option<u64>,
    /// None for v1 and pre-epoch blobs (slot 0, used at once).
    pub placement: Option<Placement>,
    pub version: u8,
}

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

/// Standard alphabet, padded or unpadded (the server accepts both).
pub fn unb64(text: &str) -> Result<Vec<u8>, String> {
    use base64::engine::{
        general_purpose::GeneralPurpose, DecodePaddingMode, GeneralPurposeConfig,
    };
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    LENIENT.decode(text).map_err(|e| format!("bad base64: {e}"))
}

/// The device identity key (ECDSA P-256), sent in `auth` and every announce.
pub struct Identity {
    pair: EcdsaKeyPair,
}

impl Identity {
    pub fn generate() -> Result<Self, String> {
        let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING)
            .map_err(|_| "identity key generation failed")?;
        Ok(Self { pair })
    }

    /// Raw uncompressed point (65 bytes), the form WebCrypto exports.
    pub fn public_b64(&self) -> String {
        b64(self.pair.public_key().as_ref())
    }

    /// P1363 (64-byte r||s) signature over domain || decimal user id || key.
    pub fn sign_announce(&self, user_id: i64, ephemeral_pub: &[u8]) -> Result<String, String> {
        let msg = announce_message(user_id, ephemeral_pub);
        let sig = self
            .pair
            .sign(&SystemRandom::new(), &msg)
            .map_err(|_| "announce signing failed")?;
        Ok(b64(sig.as_ref()))
    }
}

fn announce_message(user_id: i64, ephemeral_pub: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(ANNOUNCE_DOMAIN.len() + 20 + ephemeral_pub.len());
    m.extend_from_slice(ANNOUNCE_DOMAIN);
    m.extend_from_slice(user_id.to_string().as_bytes());
    m.extend_from_slice(ephemeral_pub);
    m
}

pub fn verify_announce(
    identity_pub_b64: &str,
    user_id: i64,
    ephemeral_pub_b64: &str,
    signature_b64: &str,
) -> bool {
    let (Ok(identity), Ok(ephemeral), Ok(sig)) = (
        unb64(identity_pub_b64),
        unb64(ephemeral_pub_b64),
        unb64(signature_b64),
    ) else {
        return false;
    };
    signature::UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, identity)
        .verify(&announce_message(user_id, &ephemeral), &sig)
        .is_ok()
}

/// The per-join ephemeral ECDH key. Reusable for every peer.
pub struct Ephemeral {
    key: PrivateKey,
    public: Vec<u8>,
}

impl Ephemeral {
    pub fn generate() -> Result<Self, String> {
        let key = PrivateKey::generate(&ECDH_P256).map_err(|_| "ECDH key generation failed")?;
        Self::from_key(key)
    }

    /// For tests: a private scalar (32 bytes, big-endian).
    #[cfg(test)]
    pub fn from_scalar(d: &[u8]) -> Result<Self, String> {
        let key = PrivateKey::from_private_key(&ECDH_P256, d).map_err(|_| "bad ECDH scalar")?;
        Self::from_key(key)
    }

    fn from_key(key: PrivateKey) -> Result<Self, String> {
        let public = key
            .compute_public_key()
            .map_err(|_| "ECDH public key failed")?
            .as_ref()
            .to_vec();
        Ok(Self { key, public })
    }

    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// ECDH -> HKDF-SHA256 -> 32-byte AES-GCM wrapping key.
    fn wrapping_key(
        &self,
        peer_pub: &[u8],
        binding: Option<(i64, i64)>,
    ) -> Result<LessSafeKey, String> {
        let peer = UnparsedPublicKey::new(&ECDH_P256, peer_pub);
        let info = match binding {
            None => HKDF_INFO_V1.to_vec(),
            Some((sender, recipient)) => {
                if sender <= 0 || recipient <= 0 {
                    return Err("offer user id must be positive".into());
                }
                let mut i = HKDF_INFO_V3_LABEL.to_vec();
                i.extend_from_slice(&(sender as u64).to_be_bytes());
                i.extend_from_slice(&(recipient as u64).to_be_bytes());
                i
            }
        };
        let mut out = [0u8; 32];
        agreement::agree(&self.key, peer, "ECDH agreement failed", |secret| {
            let prk = Salt::new(HKDF_SHA256, HKDF_SALT).extract(secret);
            let info = [info.as_slice()];
            let okm = prk
                .expand(&info, &AES_256_GCM)
                .map_err(|_| "HKDF expand failed")?;
            okm.fill(&mut out).map_err(|_| "HKDF fill failed")
        })?;
        let unbound = UnboundKey::new(&AES_256_GCM, &out).map_err(|_| "AES key failed")?;
        Ok(LessSafeKey::new(unbound))
    }

    /// Wrap `room_key` for a peer. Returns (encrypted_key b64, iv b64).
    pub fn wrap(
        &self,
        peer_pub: &[u8],
        room_key: &[u8; ROOM_KEY_BYTES],
        epoch: u64,
        version: OfferVersion,
        placement: Placement,
        binding: (i64, i64),
    ) -> Result<(String, String), String> {
        let mut header = Vec::with_capacity(11);
        header.push(match version {
            OfferVersion::V1 => 1,
            OfferVersion::V2 => 2,
            OfferVersion::V3 => 3,
        });
        header.extend_from_slice(&epoch.to_be_bytes());
        if version != OfferVersion::V1 {
            if placement.slot > 1 {
                return Err("slot out of range".into());
            }
            header.push(placement.slot);
            header.push(if placement.stage { FLAG_STAGE } else { 0 });
        }
        let key = self.wrapping_key(peer_pub, (version == OfferVersion::V3).then_some(binding))?;
        let mut iv = [0u8; 12];
        SystemRandom::new()
            .fill(&mut iv)
            .map_err(|_| "rng failed")?;
        let mut data = room_key.to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::from(&header),
            &mut data,
        )
        .map_err(|_| "AES-GCM seal failed")?;
        let mut blob = header;
        blob.extend_from_slice(&data);
        Ok((b64(&blob), b64(&iv)))
    }

    /// Unwrap an offer from `from_user_id` to `my_user_id`, with every
    /// receive check of the current client (version, slot <= 1, flags).
    pub fn unwrap(
        &self,
        peer_pub: &[u8],
        encrypted_key_b64: &str,
        iv_b64: &str,
        from_user_id: i64,
        my_user_id: i64,
    ) -> Result<Unwrapped, String> {
        let blob = unb64(encrypted_key_b64)?;
        let iv: [u8; 12] = unb64(iv_b64)?
            .try_into()
            .map_err(|_| "iv must be 12 bytes")?;
        let legacy = blob.len() == ROOM_KEY_BYTES + 16;
        let (header_len, version) = if legacy {
            (0, 0)
        } else {
            match blob.first() {
                Some(1) => (9, 1),
                Some(2) => (11, 2),
                Some(3) => (11, 3),
                _ => return Err("unknown wrapped-key format".into()),
            }
        };
        if blob.len() < header_len + ROOM_KEY_BYTES + 16 {
            return Err("wrapped key too short".into());
        }
        let (header, body) = blob.split_at(header_len);
        let mut placement = None;
        let mut epoch = None;
        if header_len > 0 {
            epoch = Some(u64::from_be_bytes(header[1..9].try_into().unwrap()));
        }
        if header_len == 11 {
            let (slot, flags) = (header[9], header[10]);
            if slot > 1 || flags & !FLAG_STAGE != 0 {
                return Err("offer key slot or flags out of range".into());
            }
            placement = Some(Placement {
                slot,
                stage: flags & FLAG_STAGE != 0,
            });
        }
        let key = self.wrapping_key(
            peer_pub,
            (version == 3).then_some((from_user_id, my_user_id)),
        )?;
        let mut data = body.to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(iv),
                Aad::from(header),
                &mut data,
            )
            .map_err(|_| "AES-GCM open failed (wrong key, binding or tampered offer)")?;
        let room_key: [u8; ROOM_KEY_BYTES] =
            plain.try_into().map_err(|_| "room key must be 32 bytes")?;
        Ok(Unwrapped {
            room_key,
            epoch,
            placement,
            version,
        })
    }
}

pub fn new_room_key() -> Result<[u8; ROOM_KEY_BYTES], String> {
    let mut k = [0u8; ROOM_KEY_BYTES];
    SystemRandom::new().fill(&mut k).map_err(|_| "rng failed")?;
    Ok(k)
}

/// livekit-client derives the frame key from the UTF-8 bytes of the padded
/// standard base64 text, never from the decoded bytes (G-018).
pub fn frame_key_material(room_key: &[u8; ROOM_KEY_BYTES]) -> Vec<u8> {
    b64(room_key).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> serde_json::Value {
        serde_json::from_str(include_str!("../testdata/vectors.json")).unwrap()
    }

    #[test]
    fn webcrypto_announce_signature_verifies() {
        let v = vectors();
        assert!(verify_announce(
            v["announce_identity_public"].as_str().unwrap(),
            1,
            v["sender_ecdh_public"].as_str().unwrap(),
            v["announce_signature"].as_str().unwrap(),
        ));
        // Bound to the user id: the same signature for user 2 fails.
        assert!(!verify_announce(
            v["announce_identity_public"].as_str().unwrap(),
            2,
            v["sender_ecdh_public"].as_str().unwrap(),
            v["announce_signature"].as_str().unwrap(),
        ));
    }

    #[test]
    fn webcrypto_offers_unwrap() {
        let v = vectors();
        let me = Ephemeral::from_scalar(
            &unb64(v["recipient_ecdh_private_d"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            b64(me.public()),
            v["recipient_ecdh_public"].as_str().unwrap()
        );
        let sender = unb64(v["sender_ecdh_public"].as_str().unwrap()).unwrap();
        let room_key = v["room_key"].as_str().unwrap();
        for offer in v["offers"].as_array().unwrap() {
            let got = me
                .unwrap(
                    &sender,
                    offer["encrypted_key"].as_str().unwrap(),
                    offer["iv"].as_str().unwrap(),
                    1,
                    7,
                )
                .unwrap();
            assert_eq!(b64(&got.room_key), room_key);
            assert_eq!(got.epoch, offer["epoch"].as_u64());
            assert_eq!(got.version as u64, offer["version"].as_u64().unwrap());
            if got.version >= 2 {
                let p = got.placement.unwrap();
                assert_eq!(p.slot as u64, offer["slot"].as_u64().unwrap());
                assert_eq!(p.stage, offer["stage"].as_bool().unwrap());
            }
        }
        // A v3 offer unwraps only in the direction it was made for.
        let v3 = &v["offers"][2];
        assert!(me
            .unwrap(
                &sender,
                v3["encrypted_key"].as_str().unwrap(),
                v3["iv"].as_str().unwrap(),
                7,
                1
            )
            .is_err());
    }

    #[test]
    fn round_trip_every_version_and_reject_bad_slot() {
        let a = Ephemeral::generate().unwrap();
        let b = Ephemeral::generate().unwrap();
        let key = new_room_key().unwrap();
        for version in [OfferVersion::V1, OfferVersion::V2, OfferVersion::V3] {
            let p = Placement {
                slot: 1,
                stage: true,
            };
            let (ek, iv) = a.wrap(b.public(), &key, 9, version, p, (3, 4)).unwrap();
            let got = b.unwrap(a.public(), &ek, &iv, 3, 4).unwrap();
            assert_eq!(got.room_key, key);
            assert_eq!(got.epoch, Some(9));
        }
        // Tampered slot byte (2) is refused before decryption.
        let (ek, iv) = a
            .wrap(
                b.public(),
                &key,
                1,
                OfferVersion::V2,
                Placement {
                    slot: 0,
                    stage: false,
                },
                (3, 4),
            )
            .unwrap();
        let mut blob = unb64(&ek).unwrap();
        blob[9] = 2;
        assert!(b.unwrap(a.public(), &b64(&blob), &iv, 3, 4).is_err());
    }

    #[test]
    fn frame_key_is_base64_text_bytes() {
        let key = [7u8; 32];
        assert_eq!(frame_key_material(&key), b64(&key).as_bytes());
    }

    #[test]
    fn own_signature_verifies() {
        let id = Identity::generate().unwrap();
        let eph = Ephemeral::generate().unwrap();
        let sig = id.sign_announce(42, eph.public()).unwrap();
        assert!(verify_announce(
            &id.public_b64(),
            42,
            &b64(eph.public()),
            &sig
        ));
    }
}
