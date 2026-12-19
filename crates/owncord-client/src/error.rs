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

/// Opening, closing or changing a DM (a group included) failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DmError {
    /// The command could not be queued.
    #[error("{0}")]
    Client(#[from] ClientError),
    /// The server refused: a block, or the person takes no DMs from the
    /// viewer (one answer for every cause, by design).
    #[error("you can't message this user")]
    Refused,
    /// The viewer is timed out and may not start a new DM.
    #[error("you are timed out")]
    TimedOut,
    /// The person or the DM does not exist.
    #[error("not found")]
    NotFound,
    /// Too many DM opens in a minute.
    #[error("too many attempts")]
    RateLimited,
    /// The server took the request as malformed: a group with too few or
    /// too many people, a name over 100 characters, a group route on a 1:1
    /// DM, or a change that changes nothing (every person added is already
    /// a member). The UI checks these first, so this is the late answer
    /// (D-132).
    #[error("the server did not accept the request")]
    Rejected,
    /// The group already has its 10 members (`GROUP_DM_FULL`).
    #[error("the group is full")]
    Full,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

impl From<owncord_core::ApiError> for DmError {
    fn from(e: owncord_core::ApiError) -> Self {
        use owncord_proto::RestErrorCode as Code;
        match e {
            owncord_core::ApiError::Transport(TransportError::Http { status, api_code }) => {
                match (status, api_code) {
                    (400, _) => Self::Rejected,
                    (409, Some(Code::GroupDmFull)) => Self::Full,
                    (403, Some(Code::TimedOut)) => Self::TimedOut,
                    (403, _) => Self::Refused,
                    (404, _) => Self::NotFound,
                    (429, _) => Self::RateLimited,
                    _ => Self::Failed,
                }
            }
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::RestErrorCode;

    fn http(status: u16, api_code: Option<RestErrorCode>) -> owncord_core::ApiError {
        owncord_core::ApiError::Transport(TransportError::Http { status, api_code })
    }

    #[test]
    fn dm_refusals_map_to_what_the_ui_says() {
        assert_eq!(
            DmError::from(http(403, Some(RestErrorCode::TimedOut))),
            DmError::TimedOut
        );
        assert_eq!(
            DmError::from(http(403, Some(RestErrorCode::Forbidden))),
            DmError::Refused
        );
        assert_eq!(DmError::from(http(404, None)), DmError::NotFound);
        assert_eq!(DmError::from(http(429, None)), DmError::RateLimited);
        assert_eq!(DmError::from(http(500, None)), DmError::Failed);
        assert_eq!(DmError::from(http(400, None)), DmError::Rejected);
        assert_eq!(
            DmError::from(http(409, Some(RestErrorCode::GroupDmFull))),
            DmError::Full
        );
        // A 409 for another cause is not "full".
        assert_eq!(DmError::from(http(409, None)), DmError::Failed);
        assert_eq!(
            DmError::from(owncord_core::ApiError::BadReply),
            DmError::Failed
        );
    }
}
