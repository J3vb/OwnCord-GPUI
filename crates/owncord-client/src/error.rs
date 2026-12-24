//! Client errors (section 6.1).

use owncord_core::Busy;

use crate::voice_identity::IdentityError;
use owncord_text::profile_input::{AboutError, BannerColorError, DisplayNameError};
use owncord_transport::TransportError;

/// A sign-in, registration or recovery call failed: a transport, HTTP or
/// decode failure, or the server refused it (then with what it said).
pub use owncord_transport::SignInError;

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
    /// The voice identity key could not be loaded, so no call is joined.
    /// The join that said so started another load.
    #[error("voice encryption is not ready: {0}")]
    VoiceKey(IdentityError),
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
    /// The server's wait for new members runs.
    #[error("new members have to wait")]
    NewMember,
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
    /// A message request is no longer waiting: it was decided on another
    /// device, or is gone (409 or 404). The request list is read again, so
    /// the row leaves by itself (D-135).
    #[error("the request is no longer waiting")]
    Stale,
    /// A message request was accepted, but the conversation could not be
    /// read: it joins the list on a later read.
    #[error("the request was accepted, its conversation is not open yet")]
    NotOpenYet,
    /// No usable answer came: the change may have been made.
    #[error("the server did not confirm")]
    Unconfirmed,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

impl DmError {
    /// A decision on a message request failed: a 409 or 404 is
    /// [`DmError::Stale`] (the request already left), anything else as for
    /// a DM route.
    pub fn from_request(e: owncord_core::ApiError) -> Self {
        match e.status() {
            Some(404 | 409) => Self::Stale,
            _ => Self::from(e),
        }
    }
}

impl From<owncord_core::ApiError> for DmError {
    fn from(e: owncord_core::ApiError) -> Self {
        use owncord_proto::RestErrorCode as Code;
        match e {
            owncord_core::ApiError::Transport(e) if e.may_have_been_carried_out() => {
                Self::Unconfirmed
            }
            owncord_core::ApiError::Transport(TransportError::Http { status, api_code }) => {
                match (status, api_code) {
                    (400, _) => Self::Rejected,
                    (409, Some(Code::GroupDmFull)) => Self::Full,
                    (403, Some(Code::TimedOut)) => Self::TimedOut,
                    (403, Some(Code::NewMemberWait)) => Self::NewMember,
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

/// A privacy call (direct message switches, blocked users) failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PrivacyError {
    /// The command could not be queued.
    #[error("{0}")]
    Client(#[from] ClientError),
    /// The server does not have the route (404 or 405 on a server older
    /// than the feature).
    #[error("privacy settings are not available here")]
    Unavailable,
    /// The server refused the call (400 or 403).
    #[error("the server refused the change")]
    Rejected,
    /// Too many changes in a minute (10 for the switches; blocks share a
    /// budget with blocking).
    #[error("too many attempts")]
    RateLimited,
    /// No usable answer came: the change may have been made.
    #[error("the server did not confirm")]
    Unconfirmed,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

impl From<owncord_core::ApiError> for PrivacyError {
    fn from(e: owncord_core::ApiError) -> Self {
        match e {
            owncord_core::ApiError::Transport(e) if e.may_have_been_carried_out() => {
                Self::Unconfirmed
            }
            owncord_core::ApiError::Transport(TransportError::Http { status, .. }) => {
                match status {
                    404 | 405 => Self::Unavailable,
                    400 | 403 => Self::Rejected,
                    429 => Self::RateLimited,
                    _ => Self::Failed,
                }
            }
            // The session ending (or no route on a bare connector) is a
            // failure to retry, not a server without the feature.
            owncord_core::ApiError::Unavailable => Self::Failed,
            _ => Self::Failed,
        }
    }
}

/// The field checks of a profile save, one per field; each is `None` when
/// that field is fine (or not sent).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileFieldErrors {
    /// The display name.
    pub display_name: Option<DisplayNameError>,
    /// The about text.
    pub about: Option<AboutError>,
    /// The banner colour.
    pub banner_color: Option<BannerColorError>,
}

/// Saving the profile failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProfileEditError {
    /// The command could not be queued.
    #[error("{0}")]
    Client(#[from] ClientError),
    /// A field is not valid; nothing was sent.
    #[error("a profile field is not valid")]
    Invalid(ProfileFieldErrors),
    /// The session has no profile route, or does not know the user's own
    /// member row yet (before `ready`).
    #[error("the profile cannot be saved now")]
    Unavailable,
    /// The server refused a value (400), such as a display name that is
    /// another account's username.
    #[error("the server refused the profile")]
    Rejected,
    /// The user is timed out and may not change their name.
    #[error("you are timed out")]
    TimedOut,
    /// Too many saves in a minute (10).
    #[error("too many attempts")]
    RateLimited,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

impl From<owncord_core::ApiError> for ProfileEditError {
    fn from(e: owncord_core::ApiError) -> Self {
        use owncord_proto::RestErrorCode as Code;
        match e {
            owncord_core::ApiError::Transport(TransportError::Http { status, api_code }) => {
                match (status, api_code) {
                    (403, Some(Code::TimedOut)) => Self::TimedOut,
                    (400 | 403, _) => Self::Rejected,
                    (429, _) => Self::RateLimited,
                    _ => Self::Failed,
                }
            }
            owncord_core::ApiError::Unavailable => Self::Unavailable,
            _ => Self::Failed,
        }
    }
}

/// Checks and normalises every field of a save; the error holds the verdict
/// of each field.
///
/// # Errors
///
/// [`ProfileEditError::Invalid`] when any field fails.
pub(crate) fn check_profile(
    changes: owncord_core::ProfileChanges,
) -> Result<owncord_core::ProfileChanges, ProfileEditError> {
    use owncord_text::profile_input::{check_about, check_banner_color, check_display_name};
    let display_name = changes.display_name.as_deref().map(check_display_name);
    let about = changes.about.as_deref().map(check_about);
    let banner_color = changes.banner_color.as_deref().map(check_banner_color);
    let errors = ProfileFieldErrors {
        display_name: display_name
            .as_ref()
            .and_then(|r| r.as_ref().err().copied()),
        about: about.as_ref().and_then(|r| r.as_ref().err().copied()),
        banner_color: banner_color
            .as_ref()
            .and_then(|r| r.as_ref().err().copied()),
    };
    if errors != ProfileFieldErrors::default() {
        return Err(ProfileEditError::Invalid(errors));
    }
    Ok(owncord_core::ProfileChanges {
        display_name: display_name.and_then(Result::ok),
        about: about.and_then(Result::ok),
        banner_color: banner_color.and_then(Result::ok),
    })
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
        assert_eq!(
            DmError::from(http(403, Some(RestErrorCode::NewMemberWait))),
            DmError::NewMember
        );
        // The server may have made the change before the answer was lost.
        assert_eq!(DmError::from(http(502, None)), DmError::Unconfirmed);
        let lost = owncord_core::ApiError::Transport(TransportError::Closed);
        assert_eq!(DmError::from(lost), DmError::Unconfirmed);
        let away = owncord_core::ApiError::Transport(TransportError::Offline);
        assert_eq!(DmError::from(away), DmError::Failed);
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

    #[test]
    fn a_decision_on_a_request_that_left_is_stale_and_other_refusals_are_not() {
        assert_eq!(DmError::from_request(http(409, None)), DmError::Stale);
        assert_eq!(
            DmError::from_request(http(409, Some(RestErrorCode::Conflict))),
            DmError::Stale
        );
        assert_eq!(DmError::from_request(http(404, None)), DmError::Stale);
        assert_eq!(DmError::from_request(http(429, None)), DmError::RateLimited);
        assert_eq!(DmError::from_request(http(500, None)), DmError::Unconfirmed);
        assert_eq!(
            DmError::from_request(owncord_core::ApiError::Unavailable),
            DmError::Failed
        );
    }

    #[test]
    fn profile_refusals_map_to_what_the_ui_says() {
        assert_eq!(
            ProfileEditError::from(http(403, Some(RestErrorCode::TimedOut))),
            ProfileEditError::TimedOut
        );
        assert_eq!(
            ProfileEditError::from(http(403, Some(RestErrorCode::Forbidden))),
            ProfileEditError::Rejected
        );
        assert_eq!(
            ProfileEditError::from(http(400, None)),
            ProfileEditError::Rejected
        );
        assert_eq!(
            ProfileEditError::from(http(429, Some(RestErrorCode::RateLimited))),
            ProfileEditError::RateLimited
        );
        assert_eq!(
            ProfileEditError::from(http(502, None)),
            ProfileEditError::Failed
        );
        assert_eq!(
            ProfileEditError::from(owncord_core::ApiError::Unavailable),
            ProfileEditError::Unavailable
        );
    }

    #[test]
    fn privacy_refusals_map_to_what_the_ui_says() {
        for (status, want) in [
            (400, PrivacyError::Rejected),
            (403, PrivacyError::Rejected),
            (404, PrivacyError::Unavailable),
            (405, PrivacyError::Unavailable),
            (429, PrivacyError::RateLimited),
            (500, PrivacyError::Unconfirmed),
        ] {
            assert_eq!(PrivacyError::from(http(status, None)), want, "{status}");
        }
        assert_eq!(
            PrivacyError::from(http(429, Some(RestErrorCode::RateLimited))),
            PrivacyError::RateLimited
        );
        // A session that is ending answers Unavailable: retry, don't hide.
        assert_eq!(
            PrivacyError::from(owncord_core::ApiError::Unavailable),
            PrivacyError::Failed
        );
        assert_eq!(
            PrivacyError::from(owncord_core::ApiError::BadReply),
            PrivacyError::Failed
        );
    }

    #[test]
    fn a_save_is_checked_per_field_and_normalised() {
        use owncord_core::ProfileChanges;
        let ok = check_profile(ProfileChanges {
            display_name: Some("  Ann   Lee ".into()),
            about: None,
            banner_color: Some("#ABCDEF".into()),
        });
        assert_eq!(
            ok,
            Ok(ProfileChanges {
                display_name: Some("Ann Lee".into()),
                about: None,
                banner_color: Some("#abcdef".into()),
            })
        );
        let bad = check_profile(ProfileChanges {
            display_name: Some("x".repeat(33)),
            about: Some("fine".into()),
            banner_color: Some("blue".into()),
        });
        assert_eq!(
            bad,
            Err(ProfileEditError::Invalid(ProfileFieldErrors {
                display_name: Some(DisplayNameError::TooLong),
                about: None,
                banner_color: Some(BannerColorError::Malformed),
            }))
        );
    }
}
