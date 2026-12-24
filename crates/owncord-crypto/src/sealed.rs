//! Sealing of small local files (section 11.3): AES-256-GCM under a random
//! key that the caller keeps in the OS keychain.
//!
//! A sealed file is `version (1) | nonce (12) | ciphertext | tag (16)`. The
//! version byte and the caller's `context` (which account the file belongs
//! to) are authenticated, so a file moved to another account does not open.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::{CryptoError, encoding};

const VERSION: u8 = 1;
const KEY_BYTES: usize = 32;
const TAG_BYTES: usize = 16;

/// The key of one account's sealed file. Wiped on drop.
pub struct FileKey(Zeroizing<[u8; KEY_BYTES]>);

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey([redacted])")
    }
}

impl FileKey {
    /// A new random key.
    ///
    /// # Errors
    ///
    /// [`CryptoError::Rng`].
    pub fn generate() -> Result<Self, CryptoError> {
        let mut key = Zeroizing::new([0u8; KEY_BYTES]);
        SystemRandom::new()
            .fill(&mut *key)
            .map_err(|_| CryptoError::Rng)?;
        Ok(Self(key))
    }

    /// The key as base64 text, for the keychain.
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(encoding::encode(&*self.0))
    }

    /// Reads [`FileKey::to_text`].
    ///
    /// # Errors
    ///
    /// [`CryptoError::BadFormat`].
    pub fn from_text(text: &str) -> Result<Self, CryptoError> {
        Ok(Self(Zeroizing::new(encoding::decode_array(text)?)))
    }

    fn aead(&self) -> Result<LessSafeKey, CryptoError> {
        UnboundKey::new(&AES_256_GCM, &*self.0)
            .map(LessSafeKey::new)
            .map_err(|_| CryptoError::Internal)
    }

    /// Seals `plain` for the account `context` names, under a new nonce.
    ///
    /// # Errors
    ///
    /// [`CryptoError::Rng`] or [`CryptoError::Internal`].
    pub fn seal(&self, context: &[u8], plain: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| CryptoError::Rng)?;
        let mut body = Zeroizing::new(Vec::with_capacity(plain.len() + TAG_BYTES));
        body.extend_from_slice(plain);
        self.aead()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(bound(context)),
                &mut *body,
            )
            .map_err(|_| CryptoError::Internal)?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + body.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// Opens what [`FileKey::seal`] wrote for the same `context`.
    ///
    /// # Errors
    ///
    /// [`CryptoError::BadFormat`] for another layout and
    /// [`CryptoError::OpenFailed`] for another key, another account or
    /// changed bytes.
    pub fn open(&self, context: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let Some((&VERSION, rest)) = sealed.split_first() else {
            return Err(CryptoError::BadFormat);
        };
        let (nonce, body) = rest
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(CryptoError::BadFormat)?;
        let mut data = Zeroizing::new(body.to_vec());
        let len = self
            .aead()?
            .open_in_place(
                Nonce::assume_unique_for_key(*nonce),
                Aad::from(bound(context)),
                &mut data,
            )
            .map_err(|_| CryptoError::OpenFailed)?
            .len();
        data.truncate(len);
        Ok(data)
    }
}

fn bound(context: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(1 + context.len());
    aad.push(VERSION);
    aad.extend_from_slice(context);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_same_key_and_account() {
        let key = FileKey::generate().unwrap();
        let sealed = key.seal(b"a#7", "héllo".as_bytes()).unwrap();
        assert!(!sealed.windows(3).any(|w| w == b"llo"));
        assert_ne!(sealed, key.seal(b"a#7", "héllo".as_bytes()).unwrap());

        let again = FileKey::from_text(&key.to_text()).unwrap();
        assert_eq!(&*again.open(b"a#7", &sealed).unwrap(), "héllo".as_bytes());
        assert_eq!(key.open(b"a#8", &sealed), Err(CryptoError::OpenFailed));
        let other = FileKey::generate().unwrap();
        assert_eq!(other.open(b"a#7", &sealed), Err(CryptoError::OpenFailed));
    }

    /// A file an earlier build sealed still opens (D-553).
    #[test]
    fn the_format_stays() {
        let key = FileKey::from_text("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=").unwrap();
        let sealed = "AWVmZ2hpamtsbW5vcC6m9ZNw6PWi3lNAFPVNZTBBP/E//DA=";
        let plain = key.open(b"a#7", &encoding::decode(sealed).unwrap());
        assert_eq!(&*plain.unwrap(), "héllo".as_bytes());
    }

    #[test]
    fn changed_or_cut_bytes_do_not_open() {
        let key = FileKey::generate().unwrap();
        let sealed = key.seal(b"", b"text").unwrap();
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(key.open(b"", &bad).is_err(), "byte {i}");
            assert!(key.open(b"", &sealed[..i]).is_err(), "cut at {i}");
        }
        assert!(FileKey::from_text("QUJD").is_err());
    }
}
