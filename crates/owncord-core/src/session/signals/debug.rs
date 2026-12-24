//! Parts of how a [`VoiceSignal`] shows in the log.

use super::VoiceSignal;

impl VoiceSignal {
    /// What the server did not take.
    pub(super) fn fmt_refused(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::JoinFailed {
                request,
                code,
                sent,
                retry_after,
            } => f
                .debug_struct("JoinFailed")
                .field("request", request)
                .field("code", code)
                .field("sent", sent)
                .field("retry_after", retry_after)
                .finish(),
            Self::VideoRefused {
                video,
                request,
                code,
            } => f
                .debug_struct("VideoRefused")
                .field("video", video)
                .field("request", request)
                .field("code", code)
                .finish(),
            Self::SelfStateRefused {
                state,
                code,
                retry_after,
            } => f
                .debug_struct("SelfStateRefused")
                .field("state", state)
                .field("code", code)
                .field("retry_after", retry_after)
                .finish(),
            _ => Ok(()),
        }
    }

    /// The signals of a connection that is back; a roster is only counted.
    pub(super) fn fmt_back(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready {
                me,
                roster,
                after_restart,
                complete,
                away,
            } => f
                .debug_struct("Ready")
                .field("me", me)
                .field("roster", &roster.len())
                .field("after_restart", after_restart)
                .field("complete", complete)
                .field("away", away)
                .finish(),
            Self::Resumed {
                me,
                after_restart,
                away,
            } => f
                .debug_struct("Resumed")
                .field("me", me)
                .field("after_restart", after_restart)
                .field("away", away)
                .finish(),
            _ => Ok(()),
        }
    }
}
