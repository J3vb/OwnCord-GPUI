//! The one error type of the crate. No variant carries key material or
//! peer-controlled text, so an error is safe to log.

/// Why an E2EE operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum CryptoError {
    /// Bad base64, a wrong length, or bytes that are not a key of the
    /// expected kind.
    #[error("malformed key material")]
    BadFormat,
    /// An offer whose first byte names no known layout (this includes the
    /// pre-epoch headerless layout, which no supported client sends).
    #[error("unknown wrapped-key format")]
    UnknownOfferFormat,
    /// An offer's key slot is above 1 or it sets a reserved flag.
    #[error("offer key slot or flags out of range")]
    BadPlacement,
    /// An epoch above 2^53 - 1, the largest the current client can
    /// represent.
    #[error("offer epoch out of range")]
    EpochRange,
    /// An announce signature did not verify.
    #[error("signature did not verify")]
    BadSignature,
    /// An offer did not decrypt: wrong key, wrong direction (v3), or altered
    /// in transit.
    #[error("offer did not decrypt")]
    OpenFailed,
    /// The system random source failed.
    #[error("the system random source failed")]
    Rng,
    /// The crypto library refused an operation that valid input never
    /// triggers.
    #[error("crypto library failure")]
    Internal,
}
