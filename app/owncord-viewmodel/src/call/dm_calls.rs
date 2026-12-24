//! DM calls per session: what rings, the user's own ring, and which of the
//! call's faces a DM shows.
//!
//! Core sends the whole state on every change ([`CallsView`]); this joins it
//! with the voice roster and the call this device holds. The decision
//! follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/DmCallViewModel.ts`
//! (`deriveCallView`).

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{
    CallLog, CallStatus, CallsView, ChannelId, Delta, DeltaKind, DmRow, EngineState, IncomingCall,
    OutgoingCall, RingPhase, SessionId, UserId,
};

use crate::call::roster::VoiceRoster;
use crate::time::parse_ms;

/// Why nobody is in the user's call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    /// Everybody it rang at declined.
    Declined,
    /// It rang for the whole time.
    NoAnswer,
    /// The other person of a 1:1 shows as offline.
    Offline,
    /// The ring never went out.
    NotRung,
}

/// What a DM shows of its call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DmCallView {
    /// No call.
    #[default]
    None,
    /// It rings here.
    Incoming(IncomingCall),
    /// Others are in the call; the user is not.
    Live {
        /// Who, in the order they came.
        in_room: Vec<UserId>,
        /// The call the user would leave by joining.
        leaves: Option<(SessionId, ChannelId)>,
    },
    /// The user is in it alone and it rings at the others.
    Outgoing {
        /// Who has neither joined nor declined.
        pending: Arc<[UserId]>,
        /// When it stops ringing.
        until: std::time::Instant,
    },
    /// The user is in it alone and the ring is over.
    Unanswered(Unanswered),
    /// The user is in the call.
    Connected {
        /// The others in it, in the order they came.
        others: Vec<UserId>,
        /// The other person of a 1:1 was there and left.
        peer_left: bool,
        /// Ringing again reaches somebody: the other person left, or a
        /// member of the group is not in the call.
        can_ring_again: bool,
    },
}

/// The mark a DM's row and tab carry while it has a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallMark {
    /// It rings here.
    Incoming,
    /// The user calls, and nobody is there yet.
    Calling,
    /// Somebody is in the call.
    InCall,
}

impl DmCallView {
    /// The mark of the DM's row.
    #[must_use]
    pub fn mark(&self) -> Option<CallMark> {
        match self {
            Self::None => None,
            Self::Incoming(_) => Some(CallMark::Incoming),
            Self::Outgoing { .. } => Some(CallMark::Calling),
            Self::Live { .. } | Self::Unanswered(_) | Self::Connected { .. } => {
                Some(CallMark::InCall)
            }
        }
    }
}

/// The channel this device's call is in, or is joining.
pub fn call_channel(status: &CallStatus) -> Option<(SessionId, ChannelId)> {
    match status {
        CallStatus::Idle => None,
        CallStatus::Joining {
            session, channel, ..
        } => Some((*session, *channel)),
        CallStatus::Held { owner, .. } => Some((owner.session_id, owner.channel)),
    }
}

/// How many whole minutes a logged call lasted; `None` while it runs. Times
/// that do not parse count as none.
pub fn call_minutes(call: &CallLog) -> Option<i64> {
    let ended = call.ended_at.as_ref()?;
    let lasted = parse_ms(&ended.0)
        .zip(parse_ms(&call.started_at.0))
        .map_or(0, |(end, start)| end.saturating_sub(start));
    Some(lasted.max(0) / 60_000)
}

/// The DM call state of every session.
#[derive(Debug, Default)]
pub struct DmCalls {
    sessions: HashMap<SessionId, Arc<CallsView>>,
    /// The tries to ring that go on, by number, and the last one that ended.
    tries: Vec<u64>,
    last_try: u64,
    ended_try: u64,
    /// Where the user's ring is known not to have gone out.
    failed: Option<(SessionId, ChannelId)>,
}

impl DmCalls {
    /// No calls.
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        match &delta.kind {
            DeltaKind::CallsChanged { calls } => {
                let before = self
                    .sessions
                    .insert(delta.session_id, Arc::clone(calls))
                    .unwrap_or_default();
                before != *calls
            }
            DeltaKind::SessionEnded => self
                .sessions
                .remove(&delta.session_id)
                .is_some_and(|c| *c != CallsView::default()),
            _ => false,
        }
    }

    /// `session`'s state.
    pub fn of(&self, session: SessionId) -> Option<&CallsView> {
        self.sessions.get(&session).map(|c| &**c)
    }

    /// The call that rings here: the newest one when several servers ring.
    pub fn incoming(&self) -> Option<(SessionId, &IncomingCall)> {
        self.rings().into_iter().next()
    }

    /// Whether the call of the DM `channel` rings here.
    pub fn rings_in(&self, session: SessionId, channel: ChannelId) -> bool {
        let ring = self.of(session).and_then(|c| c.incoming.as_ref());
        ring.is_some_and(|c| c.channel == channel)
    }

    /// The calls that ring here, one per server at most, the newest first.
    pub fn rings(&self) -> Vec<(SessionId, &IncomingCall)> {
        let mut rings: Vec<_> = (self.sessions.iter())
            .filter_map(|(s, c)| Some((*s, c.incoming.as_ref()?)))
            .collect();
        rings.sort_unstable_by_key(|(s, c)| std::cmp::Reverse((c.until, *s)));
        rings
    }

    /// The user tries to ring now. Hand the number this returns to
    /// [`Self::end_try`], or to [`Self::take_back`].
    pub fn try_ring(&mut self) -> u64 {
        self.last_try += 1;
        self.tries.push(self.last_try);
        self.failed = None;
        self.last_try
    }

    /// The try `number` was none: the one before it still goes on.
    pub fn take_back(&mut self, number: u64) {
        self.tries.retain(|n| *n != number);
    }

    /// The try `number` ended. Returns whether it is the newest: a newer one
    /// speaks for itself.
    pub fn end_try(&mut self, number: u64) -> bool {
        self.take_back(number);
        let newest = number > self.ended_try && !self.tries.iter().any(|n| *n > number);
        self.ended_try = self.ended_try.max(number);
        newest
    }

    /// The user is alone in the call of `channel`, and their ring did not go
    /// out.
    pub fn set_failed(&mut self, session: SessionId, channel: ChannelId) {
        self.failed = Some((session, channel));
    }

    /// Where the user's ring did not go out.
    pub fn failed(&self) -> Option<(SessionId, ChannelId)> {
        self.failed
    }

    /// The call is over, or somebody came.
    pub fn forget_failed(&mut self) {
        self.failed = None;
    }

    /// The user's own ring in each session that has one.
    pub fn outgoing(&self) -> impl Iterator<Item = (SessionId, &OutgoingCall)> {
        self.sessions
            .iter()
            .filter_map(|(s, c)| Some((*s, c.outgoing.as_ref()?)))
    }

    /// Whether `channel`'s other person still has to accept the user's
    /// message request before a call reaches them, as far as the server
    /// told. A hint: a call may be tried all the same.
    pub fn waiting(&self, session: SessionId, channel: ChannelId) -> bool {
        self.of(session)
            .is_some_and(|c| c.waiting.contains(&channel))
    }

    /// What the DM `dm` shows: `me` is the user there, `roster` who is in
    /// that session's voice channels, `held` this device's call.
    pub fn view(
        &self,
        session: SessionId,
        dm: &DmRow,
        me: Option<UserId>,
        roster: Option<&VoiceRoster>,
        held: &CallStatus,
    ) -> DmCallView {
        let calls = self.of(session);
        let connected = matches!(held, CallStatus::Held { media, .. }
            if media.error.is_none()
                && matches!(media.state, Some(EngineState::Connected { secured: true })));
        let held = call_channel(held);
        let others: Vec<UserId> = roster.map_or_else(Vec::new, |r| {
            r.in_channel(dm.id)
                .into_iter()
                .filter(|u| Some(*u) != me)
                .collect()
        });
        if held != Some((session, dm.id)) {
            if let Some(ring) = calls.and_then(|c| c.incoming.as_ref())
                && ring.channel == dm.id
            {
                return DmCallView::Incoming(ring.clone());
            }
            return if others.is_empty() {
                DmCallView::None
            } else {
                DmCallView::Live {
                    in_room: others,
                    leaves: held,
                }
            };
        }
        let ring = calls
            .and_then(|c| c.outgoing.as_ref())
            // Anybody else in the call means that it is up, whatever the
            // ring said.
            .filter(|o| o.channel == dm.id && others.is_empty());
        if let Some(ring) = ring {
            return match ring.phase {
                RingPhase::Ringing { until } => DmCallView::Outgoing {
                    pending: Arc::clone(&ring.pending),
                    until,
                },
                RingPhase::Declined => DmCallView::Unanswered(Unanswered::Declined),
                RingPhase::NoAnswer => DmCallView::Unanswered(Unanswered::NoAnswer),
                RingPhase::Offline => DmCallView::Unanswered(Unanswered::Offline),
            };
        }
        if others.is_empty() && self.failed == Some((session, dm.id)) {
            return DmCallView::Unanswered(Unanswered::NotRung);
        }
        let peer_left = !dm.is_group
            && others.is_empty()
            && calls
                .and_then(|c| c.answered)
                .is_some_and(|a| a.channel == dm.id && a.alone);
        let absent = dm.is_group && dm.peers.iter().any(|p| !others.contains(&p.id));
        // The ring is gone with a lost connection, or the caller hung up
        // while the user answered.
        let alone = !dm.is_group && others.is_empty() && connected && self.tries.is_empty();
        DmCallView::Connected {
            others,
            peer_left,
            can_ring_again: peer_left || absent || alone,
        }
    }
}

#[cfg(test)]
mod tests;
