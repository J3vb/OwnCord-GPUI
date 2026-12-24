//! The joins a session sent and the stays they asked for: which of them a
//! `voice_token` or a `voice_leave`, which name only the channel, is about.

use std::time::Duration;

use owncord_proto::{ChannelId, RequestId};
use tokio::time::Instant;

use super::{JOIN_ANSWER_WAIT, SessionVoice};

/// Stays remembered per session at most.
const MAX_STAYS: usize = 8;
/// How long an earlier stay's `voice_leave` may trail the token of a later
/// join (the current client's `joinRequest.ts`).
const LEAVE_ECHO_WAIT: Duration = Duration::from_secs(10);

/// One `voice_join` this session sent: the stay in `channel` it asked for.
/// A `voice_leave` names only the channel, so the leave of an earlier stay
/// can arrive while the user is back there.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stay {
    pub(super) request: RequestId,
    channel: ChannelId,
    /// When its `voice_leave` is no longer expected; set once a later join
    /// was granted.
    expires: Option<Instant>,
    asked: Instant,
    /// The server has answered it.
    answered: bool,
}

impl SessionVoice {
    /// Records the stay a join just queued asks for.
    pub(super) fn note_stay(&mut self, request: RequestId, channel: ChannelId) {
        if self.stays.len() >= MAX_STAYS {
            self.stays.pop_front();
        }
        self.stays.push_back(Stay {
            request,
            channel,
            expires: None,
            asked: Instant::now(),
            answered: false,
        });
    }

    /// A `voice_token` names no join. The server answers one connection's
    /// joins in order, so it answers the oldest one of its channel that
    /// still waits; returns that join's request.
    pub(super) fn answers(&mut self, channel: ChannelId, now: Instant) -> Option<RequestId> {
        let at = self.stays.iter().position(|s| {
            s.channel == channel && !s.answered && now < s.asked + JOIN_ANSWER_WAIT
        })?;
        self.answered_up_to(at);
        Some(self.stays[at].request)
    }

    /// The join at `at` has its answer, so every join asked before it has
    /// had one too.
    pub(super) fn answered_up_to(&mut self, at: usize) {
        for stay in self.stays.iter_mut().take(at + 1) {
            stay.answered = true;
        }
    }

    /// The join `request` was refused: it asked for no stay.
    pub(super) fn stay_refused(&mut self, request: RequestId) {
        if let Some(at) = self.stays.iter().position(|s| s.request == request) {
            self.answered_up_to(at);
            self.stays.remove(at);
        }
    }

    /// The join `request` was granted: every stay asked for before it ended
    /// on the server, whose `voice_leave` is already on its way.
    pub(super) fn stay_granted(&mut self, request: RequestId, now: Instant) {
        let Some(granted) = self.stays.iter().position(|s| s.request == request) else {
            return;
        };
        for stay in self.stays.iter_mut().take(granted) {
            stay.expires.get_or_insert(now + LEAVE_ECHO_WAIT);
        }
    }

    /// The user's `voice_leave` for `channel` ends the oldest stay asked
    /// for there. True when that is not the `held` call and a later join of
    /// the channel is out or granted: the leave is not about the call the
    /// user is in, or on the way into (the current client's
    /// `leaveEndsEarlierStay`).
    pub(super) fn leave_ends_earlier_stay(
        &mut self,
        channel: ChannelId,
        held: Option<RequestId>,
        now: Instant,
    ) -> bool {
        self.stays.retain(|s| s.expires.is_none_or(|at| at > now));
        let Some(oldest) = self.stays.iter().position(|s| s.channel == channel) else {
            return false;
        };
        let ended = self.stays.remove(oldest);
        // Held, left for another channel and on the way back already: the
        // later join is a new stay, but this call is over.
        ended.is_none_or(|s| Some(s.request) != held)
            && self.stays.iter().skip(oldest).any(|s| s.channel == channel)
    }
}
