//! Why a call of the channel routes failed.

use owncord_core::ApiError;

use crate::error::ClientError;

/// A change of a channel, or of the viewer's consent for one, failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChannelError {
    /// The command could not be queued.
    #[error("{0}")]
    Client(#[from] ClientError),
    /// The channel is gone, or the viewer does not see it any more.
    #[error("the channel is gone")]
    Gone,
    /// Too many changes in a minute.
    #[error("too many attempts")]
    RateLimited,
    /// The server refused the change.
    #[error("the server refused the change")]
    Rejected,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

impl From<ApiError> for ChannelError {
    fn from(e: ApiError) -> Self {
        match e.status() {
            Some(404) => Self::Gone,
            Some(429) => Self::RateLimited,
            Some(400..=499) => Self::Rejected,
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_transport::TransportError;

    use super::*;

    #[test]
    fn refusals_map_to_what_the_ui_says() {
        for (status, want) in [
            (400, ChannelError::Rejected),
            (404, ChannelError::Gone),
            (409, ChannelError::Rejected),
            (429, ChannelError::RateLimited),
            (500, ChannelError::Failed),
        ] {
            let api_code = None;
            let e = ApiError::Transport(TransportError::Http { status, api_code });
            assert_eq!(ChannelError::from(e), want, "{status}");
        }
        assert_eq!(
            ChannelError::from(ApiError::Unavailable),
            ChannelError::Failed
        );
    }
}
