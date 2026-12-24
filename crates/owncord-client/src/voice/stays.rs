//! The joins a session sent and the stays they asked for: which of them a
//! `voice_token` or a `voice_leave`, which name only the channel, is about.

use std::time::Duration;

use owncord_proto::{ChannelId, RequestId};
use tokio::time::Instant;

use super::{JOIN_ANSWER_WAIT, SessionVoice, TokenSignal};

/// Stays remembered per session at most.
const MAX_STAYS: usize = 8;
/// How long an earlier stay's `voice_leave` may trail the token of a later
/// join (the current client's `joinRequest.ts`).
const LEAVE_ECHO_WAIT: Duration = Duration::from_secs(10);
/// How long the answer to a join may take that nobody waits for any more: a
/// connection that stalls is given up after 62.5 seconds, and brings the
/// answers late, in order, when it goes on before.
const LATE_ANSWER: Duration = Duration::from_secs(65);
/// How long the `voice_leave` of such a join may trail its token.
const LATE_LEAVE: Duration = Duration::from_secs(5);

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
        let at = self
            .stays
            .iter()
            .position(|s| s.channel == channel && !s.answered && now < s.asked + LATE_ANSWER)?;
        self.answered_up_to(at);
        self.stays.get(at).map(|stay| stay.request)
    }

    /// The join at `at` has its answer, so every join asked before it has
    /// had one too.
    pub(super) fn answered_up_to(&mut self, at: usize) {
        for stay in self.stays.iter_mut().take(at + 1) {
            stay.answered = true;
        }
    }

    /// The connection resumed: no join of before gets an answer any more. The
    /// one that waits can have gone out on this connection.
    pub(super) fn earlier_joins_are_over(&mut self) {
        let waits = self.outstanding.map(|o| o.request);
        for stay in &mut self.stays {
            stay.answered |= Some(stay.request) != waits;
        }
    }

    /// A new socket: only the stay of the call `kept` can still end.
    pub(super) fn keep_only_stay(&mut self, kept: Option<RequestId>) {
        self.stays.retain(|s| Some(s.request) == kept);
    }

    /// The `voice_leave` of an earlier stay in `channel` may still come.
    pub(super) fn leave_is_due(&self, channel: ChannelId, now: Instant) -> bool {
        (self.stays.iter()).any(|s| s.channel == channel && s.expires.is_some_and(|at| at > now))
    }

    /// Keeps `token`, which answered the join `answered` instead of the newer
    /// one that waits.
    ///
    /// Long after that join was sent and left, its own answer may never have
    /// come: then the token is the newer one's, and no `voice_leave` follows.
    /// It is taken for that soon (`join_unanswered`).
    pub(super) fn keep_spare(
        &mut self,
        answered: Option<RequestId>,
        token: TokenSignal,
        now: Instant,
    ) {
        let long_ago = |s: &Stay| Some(s.request) == answered && now >= s.asked + JOIN_ANSWER_WAIT;
        if self.stays.iter().any(long_ago)
            && let Some(newer) = self.outstanding.as_mut()
            && newer.channel == token.channel
        {
            newer.answer_by = newer.answer_by.min(now + LATE_LEAVE);
        }
        self.spare = Some((answered, token));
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
        self.answered_up_to(granted);
        for stay in self.stays.iter_mut().take(granted) {
            stay.expires.get_or_insert(now + LEAVE_ECHO_WAIT);
        }
    }

    /// The user's `voice_leave` for `channel`: forgets what waited for an
    /// answer from before it. True when it is about an earlier stay there
    /// than that of the `held` call, or of the join that is out.
    pub(super) fn left_earlier_stay(
        &mut self,
        channel: ChannelId,
        held: Option<RequestId>,
        now: Instant,
    ) -> bool {
        // The server answers in order: no token of before comes now.
        self.late_refresh.take_if(|(c, _)| *c == channel);
        if self.leave_ends_earlier_stay(channel, held, now) {
            return true;
        }
        self.spare.take_if(|(_, t)| t.channel == channel);
        self.cut.take_if(|c| c.join.channel == channel);
        false
    }

    /// The user's `voice_leave` for `channel` ends the oldest stay asked
    /// for there. True when that is not the `held` call and a later join of
    /// the channel is out or granted: the leave is not about the call the
    /// user is in, or on the way into (the current client's
    /// `leaveEndsEarlierStay`).
    fn leave_ends_earlier_stay(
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
        let of_it = |(join, _): &mut (Option<RequestId>, TokenSignal)| {
            join.is_some() && *join == ended.map(|s| s.request)
        };
        if self.spare.take_if(of_it).is_some()
            && let Some(newer) = self.outstanding.as_mut()
        {
            // The server goes on answering: this one is next.
            newer.answer_by = now + JOIN_ANSWER_WAIT;
        }
        // Held, left for another channel and on the way back already: the
        // later join is a new stay, but this call is over.
        ended.is_none_or(|s| Some(s.request) != held)
            && self.stays.iter().skip(oldest).any(|s| s.channel == channel)
    }
}
