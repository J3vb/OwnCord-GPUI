//! Calls and voice rooms as the view shows them.

use owncord_proto::{ChannelId, UserId};
use std::sync::Arc;

/// A DM call that rings here. Its `Debug` leaves the name out (LOG-1).
#[derive(Clone, PartialEq, Eq)]
pub struct IncomingCall {
    /// The DM.
    pub channel: ChannelId,
    /// Who rang last.
    pub from: UserId,
    /// Their username, for a caller the member list does not know.
    pub username: Arc<str>,
    /// When it stops ringing.
    pub until: std::time::Instant,
}

impl std::fmt::Debug for IncomingCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingCall")
            .field("channel", &self.channel)
            .field("from", &self.from)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

/// Where the user's own ring is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingPhase {
    /// It rings at the others.
    Ringing {
        /// When it stops.
        until: std::time::Instant,
    },
    /// Everybody it rang at declined.
    Declined,
    /// Nobody answered in time.
    NoAnswer,
    /// The other person of a 1:1 DM shows as offline. The ring still went
    /// out: somebody invisible can answer.
    Offline,
}

/// The user's own ring in a DM they are in the voice channel of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingCall {
    /// The DM.
    pub channel: ChannelId,
    /// Where it is.
    pub phase: RingPhase,
    /// Who has neither joined nor declined.
    pub pending: Arc<[UserId]>,
}

/// The voice channel the user is in, once somebody else was in it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsweredCall {
    /// The channel.
    pub channel: ChannelId,
    /// When somebody else was first there.
    pub since: std::time::Instant,
    /// Nobody else is there any more.
    pub alone: bool,
}

/// The DM call state of a session (one whole value).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallsView {
    /// The call that rings here.
    pub incoming: Option<IncomingCall>,
    /// The user's own ring.
    pub outgoing: Option<OutgoingCall>,
    /// The call the user is in.
    pub answered: Option<AnsweredCall>,
    /// 1:1 DMs whose other person has not accepted the user's message
    /// request, as far as the server told (a refused ring); by id.
    pub waiting: Arc<[ChannelId]>,
    /// The user is on Do Not Disturb here: a call makes no sound. The views
    /// hold the members of one session only.
    pub dnd: bool,
}

/// One voice channel in use.
#[derive(Clone, PartialEq, Eq)]
pub struct VoiceRoom {
    /// The channel.
    pub channel: ChannelId,
    /// When the session started, on this device's clock (Unix ms); `None`
    /// when the server did not say.
    pub started_at_ms: Option<i64>,
    /// The status line; empty for none.
    pub status: Arc<str>,
    /// Who set it.
    pub status_by: Option<UserId>,
}

impl std::fmt::Debug for VoiceRoom {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceRoom")
            .field("channel", &self.channel)
            .field("started_at_ms", &self.started_at_ms)
            .field("status_len", &self.status.len())
            .finish_non_exhaustive()
    }
}
