//! DM calls of one session (protocol.md "DM Calls").
//!
//! A call in a DM is somebody being in that DM's voice channel; the voice
//! roster says who. Ringing is the passing signal on top of it, and this
//! reducer is its whole lifetime on this side:
//!
//! ```text
//! incoming: none --call_incoming--> ringing --accepted, declined--> none
//!                                           --30 s, ringer gone---> none + missed
//!                                           --newer call----------> none + missed
//! outgoing: none --call_ring sent--> ringing --all declined--> declined
//!                                            --30 s----------> no answer
//!           none --1:1, shown offline--------> offline
//!           any  --somebody joins, the caller leaves--> none
//! ```
//!
//! The server keeps no call record, so the 30 second window is each
//! client's own. Ported from J3vb/OwnCord `Client/src/lib/voice/callRing.ts`,
//! `Client/src/features/direct-messages/callVoiceSync.ts`, `callClock.ts` and
//! `pendingRequests.ts`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::CallIncoming;
use owncord_proto::{ChannelId, UserId, WsErrorCode};
use tokio::time::Instant;

use crate::rows::clean_name;

/// How long a call rings on both sides.
pub const RING_WINDOW: Duration = Duration::from_secs(30);
/// Shortest time between two rings: the server takes one every 3 s from a
/// user, and the rest covers frames that arrive closer together than they
/// were sent.
pub const RING_SPACING: Duration = Duration::from_millis(3_250);
/// DMs remembered as waiting for the other person's acceptance.
const MAX_WAITING: usize = 256;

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

/// Something about DM calls to tell the user once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    /// A call began to ring (not a repeated ring of the same call).
    Ringing(IncomingCall),
    /// A call rang and nobody here answered it.
    Missed(IncomingCall),
    /// A call from another DM took the place of this one while it rang.
    Replaced(IncomingCall),
}

/// Who is where in voice, as far as DM calls need it.
pub trait Rooms {
    /// The voice channel the user is in, on any device.
    fn mine(&self) -> Option<ChannelId>;
    /// Whether anybody but the user is in `channel`.
    fn others_in(&self, channel: ChannelId) -> bool;
}

/// The reducer.
#[derive(Debug, Default)]
pub struct Calls {
    incoming: Option<IncomingCall>,
    outgoing: Option<OutgoingCall>,
    answered: Option<AnsweredCall>,
    waiting: BTreeSet<ChannelId>,
}

impl Calls {
    /// The state now.
    /// Without [`CallsView::dnd`], which the session knows.
    pub fn view(&self) -> CallsView {
        CallsView {
            incoming: self.incoming.clone(),
            outgoing: self.outgoing.clone(),
            answered: self.answered,
            waiting: self.waiting.iter().copied().collect(),
            dnd: false,
        }
    }

    /// `call_incoming`. A second call replaces the first; a repeated ring of the same call starts its window over. A
    /// call the user is in already does not ring.
    pub fn ring(&mut self, f: &CallIncoming, rooms: &impl Rooms, now: Instant) -> Vec<CallEvent> {
        if rooms.mine() == Some(f.channel_id) {
            return Vec::new();
        }
        let call = IncomingCall {
            channel: f.channel_id,
            from: f.from_user,
            username: clean_name(&f.username),
            until: (now + RING_WINDOW).into_std(),
        };
        let mut out = Vec::new();
        match self.incoming.replace(call.clone()) {
            Some(old) if old.channel == call.channel => return out,
            Some(old) => out.push(CallEvent::Replaced(old)),
            None => {}
        }
        out.push(CallEvent::Ringing(call));
        out
    }

    /// The user answered or declined the call in `channel` here. Returns
    /// whether it was ringing.
    pub fn settle(&mut self, channel: ChannelId) -> bool {
        self.incoming.take_if(|c| c.channel == channel).is_some()
    }

    /// `call_declined`: the user's own, from another device, stops the ring
    /// here; somebody else's takes them off the user's own ring.
    pub fn declined(&mut self, channel: ChannelId, from: UserId, me: UserId) {
        if from == me {
            self.settle(channel);
            return;
        }
        let Some(out) = self.outgoing.as_mut() else {
            return;
        };
        if out.channel != channel
            || !matches!(out.phase, RingPhase::Ringing { .. })
            || !out.pending.contains(&from)
        {
            return;
        }
        out.pending = out.pending.iter().copied().filter(|u| *u != from).collect();
        if out.pending.is_empty() {
            out.phase = RingPhase::Declined;
        }
    }

    /// A `call_ring` for `channel` went out to `callees`. `offline`: the
    /// other person of a 1:1 DM shows as offline.
    pub fn rang(&mut self, channel: ChannelId, callees: Vec<UserId>, offline: bool, now: Instant) {
        let phase = if offline {
            RingPhase::Offline
        } else {
            RingPhase::Ringing {
                until: (now + RING_WINDOW).into_std(),
            }
        };
        self.outgoing = Some(OutgoingCall {
            channel,
            phase,
            pending: callees.into(),
        });
    }

    /// The server refused the ring for `channel`.
    pub fn ring_refused(&mut self, channel: ChannelId, code: Option<WsErrorCode>) {
        self.outgoing.take_if(|o| o.channel == channel);
        if code == Some(WsErrorCode::CallRequiresAcceptance)
            && (self.waiting.len() < MAX_WAITING || self.waiting.contains(&channel))
        {
            self.waiting.insert(channel);
        }
    }

    /// Somebody else wrote in `channel`: they accepted, if it is a DM.
    pub fn message_from_other(&mut self, channel: ChannelId) {
        self.waiting.remove(&channel);
    }

    /// The user leaves their call: their own ring is over, also while no
    /// roster comes to say so.
    pub fn hung_up(&mut self) {
        self.outgoing = None;
    }

    /// `channel` is gone (a closed DM, a group left): nothing about it is
    /// kept, and its ring was not missed.
    pub fn forget(&mut self, channel: ChannelId) {
        self.settle(channel);
        self.outgoing.take_if(|o| o.channel == channel);
        self.waiting.remove(&channel);
    }

    /// The voice roster changed.
    pub fn sync(&mut self, rooms: &impl Rooms, now: Instant) -> Vec<CallEvent> {
        let mine = rooms.mine();
        let mut out = Vec::new();
        if let Some(c) = self.incoming.as_ref().map(|c| c.channel) {
            if mine == Some(c) {
                self.incoming = None;
            } else if !rooms.others_in(c) {
                out.extend(self.incoming.take().map(CallEvent::Missed));
            }
        }
        if let Some(c) = self.outgoing.as_ref().map(|o| o.channel)
            && (mine != Some(c) || rooms.others_in(c))
        {
            self.outgoing = None;
        }
        if self.answered.is_some_and(|a| Some(a.channel) != mine) {
            self.answered = None;
        }
        if let Some(channel) = mine {
            let alone = !rooms.others_in(channel);
            match self.answered.as_mut() {
                Some(a) => a.alone = alone,
                None if !alone => {
                    self.answered = Some(AnsweredCall {
                        channel,
                        since: now.into_std(),
                        alone,
                    });
                }
                None => {}
            }
        }
        self.waiting.retain(|c| !rooms.others_in(*c));
        out
    }

    /// Ends the rings whose window is over.
    pub fn expire(&mut self, now: Instant) -> Vec<CallEvent> {
        let now = now.into_std();
        if let Some(out) = self.outgoing.as_mut()
            && matches!(out.phase, RingPhase::Ringing { until } if until <= now)
        {
            out.phase = RingPhase::NoAnswer;
        }
        self.incoming
            .take_if(|c| c.until <= now)
            .map(CallEvent::Missed)
            .into_iter()
            .collect()
    }

    /// When the next ring window ends.
    pub fn next_deadline(&self) -> Option<Instant> {
        let ours = self.outgoing.as_ref().and_then(|o| match o.phase {
            RingPhase::Ringing { until } => Some(until),
            _ => None,
        });
        [ours, self.incoming.as_ref().map(|c| c.until)]
            .into_iter()
            .flatten()
            .min()
            .map(Instant::from_std)
    }
}

#[cfg(test)]
mod tests;
