//! Why a call of the channel routes failed.

use owncord_core::ApiError;
use owncord_proto::RestErrorCode;
use owncord_transport::TransportError;

use crate::error::ClientError;

/// A change of a channel, or of the viewer's consent for one, failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChannelError {
    /// The command could not be queued.
    #[error("{0}")]
    Client(#[from] ClientError),
    /// The channel or category is gone, or the viewer does not see it any
    /// more.
    #[error("the channel is gone")]
    Gone,
    /// Another channel or category has that name.
    #[error("the name is taken")]
    NameTaken,
    /// Another manager changed the list of categories first.
    #[error("the list changed")]
    Stale,
    /// The viewer may not change this (any more).
    #[error("not allowed")]
    Forbidden,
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

impl ChannelError {
    /// Why a change of the user's own temporary room failed. That route has
    /// one conflict, a name that is taken, and no code of its own for it.
    pub(crate) fn of_room(e: ApiError) -> Self {
        match &e {
            ApiError::Transport(TransportError::Http {
                api_code: Some(RestErrorCode::Conflict),
                ..
            }) => Self::NameTaken,
            _ => e.into(),
        }
    }
}

impl From<ApiError> for ChannelError {
    fn from(e: ApiError) -> Self {
        if let ApiError::Transport(TransportError::Http {
            api_code: Some(code),
            ..
        }) = &e
        {
            match code {
                RestErrorCode::CategoryNameTaken | RestErrorCode::ChannelNameTaken => {
                    return Self::NameTaken;
                }
                RestErrorCode::CategoryListStale => return Self::Stale,
                _ => {}
            }
        }
        match e.status() {
            Some(403) => Self::Forbidden,
            Some(404) => Self::Gone,
            Some(429) => Self::RateLimited,
            Some(400..=499) => Self::Rejected,
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_map_to_what_the_ui_says() {
        for (status, want) in [
            (400, ChannelError::Rejected),
            (403, ChannelError::Forbidden),
            (404, ChannelError::Gone),
            (409, ChannelError::Rejected),
            (429, ChannelError::RateLimited),
            (500, ChannelError::Failed),
        ] {
            let api_code = None;
            let e = ApiError::Transport(TransportError::Http { status, api_code });
            assert_eq!(ChannelError::from(e), want, "{status}");
        }
        for (code, want) in [
            (RestErrorCode::CategoryNameTaken, ChannelError::NameTaken),
            (RestErrorCode::CategoryListStale, ChannelError::Stale),
            (RestErrorCode::NotNsfw, ChannelError::Rejected),
        ] {
            let (status, api_code) = (409, Some(code));
            let e = ApiError::Transport(TransportError::Http { status, api_code });
            assert_eq!(ChannelError::from(e), want);
        }
        let conflict = |code| {
            let (status, api_code) = (409, Some(code));
            ApiError::Transport(TransportError::Http { status, api_code })
        };
        let taken = conflict(RestErrorCode::Conflict);
        assert_eq!(ChannelError::of_room(taken), ChannelError::NameTaken);
        let taken = conflict(RestErrorCode::Conflict);
        assert_eq!(ChannelError::from(taken), ChannelError::Rejected);
        let other = conflict(RestErrorCode::NotNsfw);
        assert_eq!(ChannelError::of_room(other), ChannelError::Rejected);
        assert_eq!(
            ChannelError::from(ApiError::Unavailable),
            ChannelError::Failed
        );
    }
}
