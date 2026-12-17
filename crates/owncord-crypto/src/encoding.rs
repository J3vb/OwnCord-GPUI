//! Base64 as the current client writes it (`btoa`: standard alphabet,
//! padded) and reads it (`atob`: padding optional).

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD as PADDED};

use crate::CryptoError;

const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Longest base64 text decoded (a P-256 point is 88 characters; an offer
/// 80). Bounds the work done on peer input before any check.
const MAX_TEXT: usize = 256;

pub(crate) fn encode(bytes: &[u8]) -> String {
    PADDED.encode(bytes)
}

pub(crate) fn decode(text: &str) -> Result<Vec<u8>, CryptoError> {
    if text.len() > MAX_TEXT {
        return Err(CryptoError::BadFormat);
    }
    LENIENT.decode(text).map_err(|_| CryptoError::BadFormat)
}

/// Decodes exactly `N` bytes.
pub(crate) fn decode_array<const N: usize>(text: &str) -> Result<[u8; N], CryptoError> {
    decode(text)?.try_into().map_err(|_| CryptoError::BadFormat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_padded_and_unpadded_and_refuses_junk() {
        assert_eq!(decode("QUJD").unwrap(), b"ABC");
        assert_eq!(decode("QUI=").unwrap(), b"AB");
        assert_eq!(decode("QUI").unwrap(), b"AB");
        assert_eq!(decode("QU_D"), Err(CryptoError::BadFormat));
        assert_eq!(
            decode(&"A".repeat(MAX_TEXT + 4)),
            Err(CryptoError::BadFormat)
        );
        assert_eq!(decode_array::<2>("QUJD"), Err(CryptoError::BadFormat));
        assert_eq!(encode(b"AB"), "QUI=");
    }
}
