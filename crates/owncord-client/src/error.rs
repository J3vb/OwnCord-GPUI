//! Client errors (section 6.1).

use owncord_core::Busy;
use owncord_transport::TransportError;

/// A sign-in step failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignInError {
    /// Transport, HTTP or decode failure, or the server refused the
    /// credentials or the code (the HTTP error carries the server code).
    #[error("sign-in failed: {0}")]
    Transport(#[from] TransportError),
}

/// A client command failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    /// The command queue is full.
    #[error("busy")]
    Busy,
    /// No live session with that id.
    #[error("no such session")]
    NoSession,
    /// The previous session of this profile is still ending: its
    /// `SessionEnded` barrier was not acknowledged in time (section 3.5).
    #[error("the previous session is still ending")]
    BarrierPending,
    /// A session of this profile is live: tear it down first.
    #[error("a session of this profile is live")]
    ProfileLive,
    /// No tokio runtime is running on this thread.
    #[error("no tokio runtime")]
    NoRuntime,
    /// The client is shutting down.
    #[error("the client is shutting down")]
    ShuttingDown,
    /// This session's voice identity key is not loaded (yet): no call can
    /// be encrypted, so none is joined (E2E-5).
    #[error("voice encryption is not ready")]
    VoiceNotReady,
    /// The voice identity key does not parse or does not belong to this
    /// session (another key in `auth`, another user).
    #[error("the voice identity key does not match this session")]
    VoiceIdentity,
}

impl From<Busy> for ClientError {
    fn from(_: Busy) -> Self {
        Self::Busy
    }
}
