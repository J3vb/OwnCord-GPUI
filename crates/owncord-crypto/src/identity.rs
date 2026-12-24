//! Device identity keys, announce signatures and safety numbers (F3 TOFU).
//!
//! Ported from J3vb/OwnCord (AGPL-3.0) `Client/src/lib/net/e2eeCrypto.ts`
//! (`signEphemeralKey`, `verifyEphemeralKeySignature`,
//! `computeRawKeyFingerprint`).

use std::fmt;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    ParsedPublicKey,
};
use owncord_proto::UserId;
use zeroize::Zeroizing;

use crate::exchange::{EphemeralPublic, VerifiedPeer, js_safe};
use crate::{CryptoError, encoding};

/// Domain prefix of the signed announce message.
const ANNOUNCE_DOMAIN: &[u8] = b"owncord-voice-e2ee-announce-v1";
/// An uncompressed P-256 point: `0x04 || x || y`.
pub(crate) const POINT_BYTES: usize = 65;
/// A P1363 (`r || s`) P-256 signature.
const SIGNATURE_BYTES: usize = 64;

/// This device's long-term ECDSA P-256 identity key. It signs every
/// announce; its public half is sent in `auth` and in every announce
/// (E2E-3). Stored in the keychain as PKCS#8 by the caller (KEY-6).
pub struct IdentityKey {
    pair: EcdsaKeyPair,
    public: IdentityPublicKey,
}

impl IdentityKey {
    /// A new random identity key.
    pub fn generate() -> Result<Self, CryptoError> {
        let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING)
            .map_err(|_| CryptoError::Rng)?;
        Self::from_pair(pair)
    }

    /// Loads a key written by [`IdentityKey::to_pkcs8`].
    pub fn from_pkcs8(der: &[u8]) -> Result<Self, CryptoError> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der)
            .map_err(|_| CryptoError::BadFormat)?;
        Self::from_pair(pair)
    }

    fn from_pair(pair: EcdsaKeyPair) -> Result<Self, CryptoError> {
        let public = IdentityPublicKey::from_bytes(pair.public_key().as_ref())?;
        Ok(Self { pair, public })
    }

    /// The private key as PKCS#8 DER, wiped when dropped.
    pub fn to_pkcs8(&self) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let doc = self.pair.to_pkcs8v1().map_err(|_| CryptoError::Internal)?;
        Ok(Zeroizing::new(doc.as_ref().to_vec()))
    }

    /// The PKCS#8 document as padded base64, for a text-only secret store
    /// (the keychain).
    pub fn to_pkcs8_text(&self) -> Result<Zeroizing<String>, CryptoError> {
        Ok(Zeroizing::new(encoding::encode(&self.to_pkcs8()?)))
    }

    /// Loads a key written by [`IdentityKey::to_pkcs8_text`].
    pub fn from_pkcs8_text(text: &str) -> Result<Self, CryptoError> {
        let der = Zeroizing::new(encoding::decode(text)?);
        Self::from_pkcs8(&der)
    }

    /// The public half.
    pub fn public(&self) -> &IdentityPublicKey {
        &self.public
    }

    /// Signs `domain || decimal user id || raw ephemeral key`, the message a
    /// peer verifies before it trusts `ephemeral` as `user`'s key.
    pub fn sign_announce(
        &self,
        user: UserId,
        ephemeral: &EphemeralPublic,
    ) -> Result<AnnounceSignature, CryptoError> {
        let sig = self
            .pair
            .sign(&SystemRandom::new(), &announce_message(user, ephemeral)?)
            .map_err(|_| CryptoError::Internal)?;
        AnnounceSignature::from_bytes(sig.as_ref())
    }
}

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityKey")
            .field("public", &self.public)
            .field("private", &"[redacted]")
            .finish()
    }
}

/// A validated identity public key (an uncompressed P-256 point).
#[derive(Clone)]
pub struct IdentityPublicKey {
    raw: [u8; POINT_BYTES],
    parsed: ParsedPublicKey,
}

impl IdentityPublicKey {
    /// Parses base64 of an uncompressed point, as announces and the member
    /// list carry it.
    pub fn from_base64(text: &str) -> Result<Self, CryptoError> {
        Self::from_bytes(&encoding::decode_array::<POINT_BYTES>(text)?)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        let raw: [u8; POINT_BYTES] = bytes.try_into().map_err(|_| CryptoError::BadFormat)?;
        if raw[0] != 0x04 {
            return Err(CryptoError::BadFormat);
        }
        let parsed = ParsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, raw)
            .map_err(|_| CryptoError::BadFormat)?;
        Ok(Self { raw, parsed })
    }

    /// Standard padded base64: the canonical text that pin sets store and
    /// compare.
    pub fn to_base64(&self) -> String {
        encoding::encode(&self.raw)
    }

    /// The safety number a user compares out of band: SHA-256 of the raw
    /// key, upper-case hex, the first 32 digits in eight groups of four.
    pub fn safety_number(&self) -> SafetyNumber {
        let hash = digest(&SHA256, &self.raw);
        let mut out = String::with_capacity(39);
        for (i, pair) in hash.as_ref().chunks(2).take(8).enumerate() {
            if i > 0 {
                out.push(' ');
            }
            for b in pair {
                out.push_str(&format!("{b:02X}"));
            }
        }
        SafetyNumber(out)
    }
}

impl PartialEq for IdentityPublicKey {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl Eq for IdentityPublicKey {}

impl fmt::Debug for IdentityPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IdentityPublicKey({})", self.safety_number())
    }
}

/// A P1363 announce signature.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AnnounceSignature([u8; SIGNATURE_BYTES]);

impl AnnounceSignature {
    /// Parses base64 of 64 bytes.
    pub fn from_base64(text: &str) -> Result<Self, CryptoError> {
        encoding::decode_array(text).map(Self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| CryptoError::Internal)
    }

    /// Standard padded base64.
    pub fn to_base64(&self) -> String {
        encoding::encode(&self.0)
    }
}

impl fmt::Debug for AnnounceSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AnnounceSignature")
    }
}

/// Checks that `identity` signed `ephemeral` as the key of `user`. The
/// returned [`VerifiedPeer`] is the only way to open an offer from `user`,
/// so no offer is ever unwrapped with a key that did not pass this check.
/// Whether `identity` itself is trusted is the pin set's question.
pub fn verify_announce(
    identity: &IdentityPublicKey,
    user: UserId,
    ephemeral: EphemeralPublic,
    signature: &AnnounceSignature,
) -> Result<VerifiedPeer, CryptoError> {
    identity
        .parsed
        .verify_sig(&announce_message(user, &ephemeral)?, &signature.0)
        .map_err(|_| CryptoError::BadSignature)?;
    Ok(VerifiedPeer::new(user, ephemeral))
}

fn announce_message(user: UserId, ephemeral: &EphemeralPublic) -> Result<Vec<u8>, CryptoError> {
    let id = js_safe(user)?.to_string();
    let key = ephemeral.as_bytes();
    let mut m = Vec::with_capacity(ANNOUNCE_DOMAIN.len() + id.len() + key.len());
    m.extend_from_slice(ANNOUNCE_DOMAIN);
    m.extend_from_slice(id.as_bytes());
    m.extend_from_slice(key);
    Ok(m)
}

/// A peer's (or this device's) safety number, e.g. `"AB12 CD34 ..."`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SafetyNumber(String);

impl SafetyNumber {
    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SafetyNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EphemeralKey;

    fn user(id: i64) -> UserId {
        UserId::new(id).unwrap()
    }

    #[test]
    fn signature_binds_user_and_key_and_survives_pkcs8() {
        let id = IdentityKey::generate().unwrap();
        let eph = EphemeralKey::generate().unwrap();
        let other = EphemeralKey::generate().unwrap();
        let sig = id.sign_announce(user(42), eph.public()).unwrap();
        let peer = verify_announce(id.public(), user(42), eph.public().clone(), &sig).unwrap();
        assert_eq!(peer.user(), user(42));
        assert_eq!(
            verify_announce(id.public(), user(43), eph.public().clone(), &sig).unwrap_err(),
            CryptoError::BadSignature
        );
        assert_eq!(
            verify_announce(id.public(), user(42), other.public().clone(), &sig).unwrap_err(),
            CryptoError::BadSignature
        );
        assert_eq!(
            id.sign_announce(user(1 << 53), eph.public()).unwrap_err(),
            CryptoError::BadFormat
        );
        let again = IdentityKey::from_pkcs8(&id.to_pkcs8().unwrap()).unwrap();
        assert_eq!(again.public(), id.public());
        let text = id.to_pkcs8_text().unwrap();
        assert_eq!(
            IdentityKey::from_pkcs8_text(&text).unwrap().public(),
            id.public()
        );
        assert!(IdentityKey::from_pkcs8_text("QUJD").is_err());
        verify_announce(
            id.public(),
            user(42),
            eph.public().clone(),
            &again.sign_announce(user(42), eph.public()).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn refuses_keys_that_are_not_uncompressed_points() {
        let good = IdentityKey::generate().unwrap().public().to_base64();
        let mut raw = encoding::decode(&good).unwrap();
        raw[0] = 0x02;
        assert!(IdentityPublicKey::from_base64(&encoding::encode(&raw)).is_err());
        raw[0] = 0x04;
        raw[64] ^= 1;
        assert!(IdentityPublicKey::from_base64(&encoding::encode(&raw)).is_err());
        assert!(IdentityPublicKey::from_base64("QUJD").is_err());
        assert!(IdentityKey::from_pkcs8(b"not der").is_err());
    }

    #[test]
    fn debug_never_shows_private_material() {
        let id = IdentityKey::generate().unwrap();
        let shown = format!("{id:?}");
        assert!(shown.contains("[redacted]"));
        assert!(!shown.contains(&id.public().to_base64()));
    }
}
