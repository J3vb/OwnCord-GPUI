//! How a session's connection is and why it is not live, in the words of the
//! event log.

use owncord_core::{ConnectionState, DropCause, TerminalReason};
use owncord_transport::Unreached;
use serde::Serialize;

use super::Event;

/// How a session's connection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// Dialling.
    Connecting,
    /// Live.
    Connected,
    /// Lost; it is tried again.
    Waiting,
    /// Waits for the user, for example about a certificate.
    NeedsUser,
    /// Over.
    Ended,
}

impl Link {
    /// The word for `state`.
    #[must_use]
    pub fn of(state: &ConnectionState) -> Self {
        match state {
            ConnectionState::Connecting { .. } => Self::Connecting,
            ConnectionState::Connected { .. } => Self::Connected,
            ConnectionState::Reconnecting { .. }
            | ConnectionState::ServerBusy
            | ConnectionState::Unreadable { .. } => Self::Waiting,
            ConnectionState::Paused(_) => Self::NeedsUser,
            // Ended for good, or torn down.
            _ => Self::Ended,
        }
    }
}

/// Why a session's connection is not live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkWhy {
    /// The server closed it, or the network cut it.
    Closed,
    /// Reading from it failed.
    ReadFailed,
    /// Writing to it failed or took too long.
    WriteFailed,
    /// Frames came faster than this app took them.
    TooFast,
    /// The server said nothing for too long.
    Silent,
    /// The server did not answer the sign-in.
    NoAnswer,
    /// A frame of the server was missing.
    Gap,
    /// A frame of the server could not be read.
    Unreadable,
    /// The server is busy.
    Busy,
    /// This device has no network.
    Offline,
    /// Nothing answers at the address.
    Down,
    /// Connecting took too long.
    Slow,
    /// Something in front of the server answered.
    Filtered,
    /// The server no longer takes the sign-in.
    SignedOut,
    /// The same sign-in is used elsewhere.
    Replaced,
    /// The account is banned.
    Banned,
    /// The app is too old or too new for the server.
    Version,
    /// Something else.
    Other,
}

impl LinkWhy {
    pub(crate) fn dropped(cause: DropCause) -> Self {
        match cause {
            DropCause::Closed { .. } => Self::Closed,
            DropCause::ReadFailed => Self::ReadFailed,
            DropCause::WriteFailed | DropCause::WriterFull => Self::WriteFailed,
            DropCause::ReaderFull => Self::TooFast,
            DropCause::Silent => Self::Silent,
            DropCause::NoAnswer => Self::NoAnswer,
            DropCause::Gap => Self::Gap,
            DropCause::Unreadable => Self::Unreadable,
            _ => Self::Other,
        }
    }

    fn unreached(why: Unreached) -> Self {
        match why {
            Unreached::Offline => Self::Offline,
            Unreached::Down => Self::Down,
            Unreached::Slow => Self::Slow,
            Unreached::Filtered => Self::Filtered,
        }
    }

    fn ended(why: TerminalReason) -> Self {
        match why {
            TerminalReason::AuthFailed => Self::SignedOut,
            TerminalReason::SessionReplaced => Self::Replaced,
            TerminalReason::EpochUnsupported { .. } => Self::Version,
            TerminalReason::Banned => Self::Banned,
            TerminalReason::SignInTimedOut => Self::NoAnswer,
            _ => Self::Other,
        }
    }
}

impl Event {
    /// The connection of `session` as an event. `dropped` is why it was lost
    /// the last time ([`crate::ClientHandle::last_drop`]).
    #[must_use]
    pub fn server(session: u64, state: &ConnectionState, dropped: Option<DropCause>) -> Self {
        use ConnectionState as S;
        // A dial that fails says more than how the last connection ended.
        let (why, dropped) = match state {
            S::Reconnecting { why: Some(why), .. } => (Some(LinkWhy::unreached(*why)), None),
            S::Connecting { .. } | S::Reconnecting { .. } => {
                (dropped.map(LinkWhy::dropped), dropped)
            }
            S::ServerBusy => (Some(LinkWhy::Busy), None),
            S::Unreadable { .. } => (Some(LinkWhy::Unreadable), None),
            S::Terminal(why) => (Some(LinkWhy::ended(*why)), None),
            _ => (None, None),
        };
        let close_code = match dropped {
            Some(DropCause::Closed { code }) => code,
            _ => None,
        };
        Self::Server {
            session,
            link: Link::of(state),
            why,
            close_code,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use owncord_core::AttemptId;

    use super::*;

    #[test]
    fn a_connection_that_is_not_live_says_why() {
        let waiting = |why| ConnectionState::Reconnecting {
            failures: 1,
            retry_at: Instant::now(),
            why,
            can_retry_now: true,
        };
        let connecting = ConnectionState::Connecting {
            attempt: AttemptId(2),
        };
        let banned = ConnectionState::Terminal(TerminalReason::Banned);
        let code = Some(1006);
        let closed = Some(DropCause::Closed { code });
        let silent = Some(DropCause::Silent);
        for (state, dropped, link, why, close_code) in [
            (waiting(None), closed, Link::Waiting, LinkWhy::Closed, code),
            (connecting, silent, Link::Connecting, LinkWhy::Silent, None),
            (
                waiting(Some(Unreached::Down)),
                closed,
                Link::Waiting,
                LinkWhy::Down,
                None,
            ),
            (
                ConnectionState::ServerBusy,
                closed,
                Link::Waiting,
                LinkWhy::Busy,
                None,
            ),
            (banned, closed, Link::Ended, LinkWhy::Banned, None),
        ] {
            let said = Event::Server {
                session: 1,
                link,
                why: Some(why),
                close_code,
            };
            assert_eq!(Event::server(1, &state, dropped), said);
        }
        let event = Event::server(1, &waiting(None), closed);
        assert_eq!(
            serde_json::to_string(&event).unwrap(),
            r#"{"code":"server.link","session":1,"link":"waiting","why":"closed","close_code":1006}"#
        );
    }
}
