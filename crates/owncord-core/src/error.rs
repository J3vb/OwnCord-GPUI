//! Core error types (section 6.1).

use owncord_transport::{PendingCert, TransportError};

/// Why a session ended for good. Only an outcome on the current attempt
/// counts (section 4.5); the client shows a dedicated screen for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalReason {
    /// `auth_error`: the token was refused (re-sign-in).
    AuthFailed,
    /// `SESSION_REPLACED`: the same device session connected elsewhere, or
    /// the account passed its connection cap. No automatic reconnect.
    SessionReplaced,
    /// `auth_error` with `protocol_epoch_unsupported`.
    EpochUnsupported {
        /// The epoch this client sent.
        client: u32,
        /// The server's epoch.
        server: u32,
        /// The oldest epoch the server accepts.
        min: u32,
    },
    /// `BANNED`.
    Banned,
    /// The first sign-in did not reach `auth_ok` within its deadline (20 s,
    /// restarted by each `SERVER_BUSY`, at most 70 s).
    SignInTimedOut,
}

/// A session-level error (section 6.1).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SessionError {
    /// The session ended for good.
    #[error("the session ended: {0:?}")]
    Terminal(TerminalReason),
    /// Waiting for the user to confirm a certificate.
    #[error("waiting for a certificate decision")]
    Paused(PendingCert),
    /// A retryable failure.
    #[error("connection failed: {0}")]
    Retryable(TransportError),
    /// The request could not reach the server; it was not sent (direct
    /// replies are never replayed).
    #[error("offline")]
    Offline,
}

/// A command queue is full: the UI shows a busy state (section 3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("busy")]
pub struct Busy;

/// A REST call failed (section 6.1).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ApiError {
    /// Transport or HTTP failure.
    #[error("request failed: {0}")]
    Transport(#[from] TransportError),
    /// The reply did not decode.
    #[error("bad reply")]
    BadReply,
}
