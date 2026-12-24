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

use crate::voice::VoiceRoster;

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
    let ms = |t: &str| crate::message_window::parse_ms(t);
    let lasted = ms(&ended.0)
        .zip(ms(&call.started_at.0))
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
mod tests {
    use std::time::Instant;

    use owncord_client::types::{
        AnsweredCall, CallMedia, DmPeer, JoinAttempt, RequestId, Rev, UserStatus, VoiceOwner,
        VoiceStateRow,
    };

    use super::*;

    const DM: i64 = 50;

    fn sid(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }
    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }
    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn dm(peers: &[i64]) -> DmRow {
        DmRow {
            id: ch(DM),
            name: Arc::from(""),
            is_group: peers.len() > 1,
            peers: peers
                .iter()
                .map(|id| DmPeer {
                    id: uid(*id),
                    username: Arc::from("u"),
                    display_name: Arc::from(""),
                    avatar: Arc::from(""),
                    status: UserStatus::Online,
                })
                .collect(),
            owner: None,
            icon: Arc::from(""),
            last_message: None,
            last_author: None,
            preview: owncord_client::types::rich_of(""),
            last_at: Arc::from(""),
        }
    }

    fn roster(users: &[i64]) -> VoiceRoster {
        let mut r = VoiceRoster::new();
        r.set(
            sid(1),
            users
                .iter()
                .map(|u| VoiceStateRow {
                    channel_id: ch(DM),
                    user_id: uid(*u),
                    muted: false,
                    deafened: false,
                    server_muted: false,
                    server_deafened: false,
                    camera: false,
                    screenshare: false,
                })
                .collect(),
        );
        r
    }

    fn ring(until: Instant) -> IncomingCall {
        IncomingCall {
            channel: ch(DM),
            from: uid(2),
            username: Arc::from("ann"),
            until,
        }
    }

    fn calls(session: u64, view: CallsView) -> DmCalls {
        let mut c = DmCalls::new();
        assert!(c.apply(&changed(session, view)));
        c
    }

    fn changed(session: u64, view: CallsView) -> Delta {
        Delta {
            session_id: sid(session),
            rev: Rev::default(),
            kind: DeltaKind::CallsChanged {
                calls: Arc::new(view),
            },
        }
    }

    fn here(session: u64, channel: i64) -> CallStatus {
        CallStatus::Joining {
            session: sid(session),
            channel: ch(channel),
            moved: false,
            resumes: Default::default(),
        }
    }

    #[test]
    fn a_logged_call_counts_whole_minutes_once_it_ended() {
        let call = |start: &str, end: Option<&str>| {
            let time = |t: &str| owncord_client::types::Timestamp(t.to_owned());
            call_minutes(&CallLog {
                started_at: time(start),
                ended_at: end.map(time),
                participants: Vec::new(),
            })
        };
        let start = "2026-12-22T10:00:00Z";
        assert_eq!(call(start, None), None);
        assert_eq!(call(start, Some("2026-12-22T10:00:59Z")), Some(0));
        assert_eq!(call(start, Some("2026-12-22T10:05:30Z")), Some(5));
        assert_eq!(call(start, Some("2026-12-22T09:00:00Z")), Some(0));
        assert_eq!(call(start, Some("later")), Some(0));
    }

    #[test]
    fn a_ring_shows_until_the_user_is_in_the_call() {
        let now = Instant::now();
        let c = calls(
            1,
            CallsView {
                incoming: Some(ring(now)),
                ..CallsView::default()
            },
        );
        let r = roster(&[2]);
        let view = |held| c.view(sid(1), &dm(&[2]), Some(uid(1)), Some(&r), &held);
        assert_eq!(view(CallStatus::Idle), DmCallView::Incoming(ring(now)));
        assert_eq!(
            view(here(1, DM)),
            DmCallView::Connected {
                others: vec![uid(2)],
                peer_left: false,
                can_ring_again: false
            }
        );
        // The same channel id on another server is another call.
        assert_eq!(view(here(2, DM)), DmCallView::Incoming(ring(now)));
    }

    #[test]
    fn a_running_call_names_the_one_it_replaces() {
        let c = DmCalls::new();
        let r = roster(&[3, 1, 2]);
        assert_eq!(
            c.view(sid(1), &dm(&[2, 3]), Some(uid(1)), Some(&r), &here(2, 9)),
            DmCallView::Live {
                in_room: vec![uid(2), uid(3)],
                leaves: Some((sid(2), ch(9)))
            }
        );
        let nobody = roster(&[]);
        assert_eq!(
            c.view(
                sid(1),
                &dm(&[2]),
                Some(uid(1)),
                Some(&nobody),
                &CallStatus::Idle
            ),
            DmCallView::None
        );
    }

    /// Edge case: tries overlap, and the first one's failure comes last.
    #[test]
    fn a_ring_that_never_went_out_can_be_tried_again() {
        let mut c = DmCalls::new();
        let view = |c: &DmCalls, users: &[i64]| {
            let r = roster(users);
            c.view(sid(1), &dm(&[2]), Some(uid(1)), Some(&r), &here(1, DM))
        };
        let failed = DmCallView::Unanswered(Unanswered::NotRung);
        c.set_failed(sid(1), ch(DM));
        assert_eq!(view(&c, &[1]), failed);
        assert_ne!(view(&c, &[1, 2]), failed, "they came by themselves");
        let first = c.try_ring();
        assert_ne!(view(&c, &[1]), failed);
        let second = c.try_ring();
        assert!(!c.end_try(first), "the second goes on");
        assert!(c.end_try(second) && !c.end_try(second));
        let (older, newer) = (c.try_ring(), c.try_ring());
        assert!(c.end_try(newer) && !c.end_try(older));

        // Two clicks while the first try goes on.
        let going = c.try_ring();
        for click in [c.try_ring(), c.try_ring()] {
            c.take_back(click);
        }
        assert!(c.end_try(going));
    }

    /// Edge case: servers ring at the same time.
    #[test]
    fn every_server_that_rings_is_listed_the_newest_first() {
        let mut c = DmCalls::new();
        let start = Instant::now();
        for (server, after) in [(1, 5), (2, 9), (3, 0)] {
            let ring = IncomingCall {
                channel: ch(DM),
                from: uid(2),
                username: "ann".into(),
                until: start + std::time::Duration::from_secs(after),
            };
            let calls = Arc::new(CallsView {
                incoming: Some(ring),
                ..CallsView::default()
            });
            c.sessions.insert(sid(server), calls);
        }
        let order: Vec<_> = c.rings().iter().map(|(s, _)| *s).collect();
        assert_eq!(order, [sid(2), sid(1), sid(3)]);
        assert_eq!(c.incoming().map(|(s, _)| s), Some(sid(2)));
    }

    /// Edge case: the other person joins before the end of the ring reached
    /// this device: the call is up.
    #[test]
    fn somebody_in_the_call_beats_the_ring() {
        let out = |phase| CallsView {
            outgoing: Some(OutgoingCall {
                channel: ch(DM),
                phase,
                pending: Arc::from([uid(2)]),
            }),
            ..CallsView::default()
        };
        let until = Instant::now();
        let view = |phase, users: &[i64]| {
            calls(1, out(phase)).view(
                sid(1),
                &dm(&[2]),
                Some(uid(1)),
                Some(&roster(users)),
                &here(1, DM),
            )
        };
        assert_eq!(
            view(RingPhase::Ringing { until }, &[1]),
            DmCallView::Outgoing {
                pending: Arc::from([uid(2)]),
                until
            }
        );
        assert_eq!(
            view(RingPhase::Declined, &[1]),
            DmCallView::Unanswered(Unanswered::Declined)
        );
        assert!(matches!(
            view(RingPhase::Ringing { until }, &[1, 2]),
            DmCallView::Connected { .. }
        ));
    }

    #[test]
    fn ringing_again_is_offered_when_it_reaches_somebody() {
        let left = CallsView {
            answered: Some(AnsweredCall {
                channel: ch(DM),
                since: Instant::now(),
                alone: true,
            }),
            ..CallsView::default()
        };
        let view = |peers: &[i64], users: &[i64]| {
            let v = calls(1, left.clone()).view(
                sid(1),
                &dm(peers),
                Some(uid(1)),
                Some(&roster(users)),
                &here(1, DM),
            );
            match v {
                DmCallView::Connected {
                    peer_left,
                    can_ring_again,
                    ..
                } => (peer_left, can_ring_again),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(view(&[2], &[1]), (true, true));
        assert_eq!(view(&[2, 3], &[1, 2]), (false, true), "3 is not there");
        assert_eq!(view(&[2, 3], &[1, 2, 3]), (false, false));
    }

    /// The connection dropped while it rang, or the caller hung up while the
    /// user answered: no ring is left, and the call is up.
    #[test]
    fn who_is_alone_without_a_ring_can_ring_again() {
        let up = |state| CallStatus::Held {
            owner: VoiceOwner {
                session_id: sid(1),
                channel: ch(DM),
                join_attempt: JoinAttempt(1),
                request_id: RequestId::from_random_bytes([1; 16]),
            },
            media: CallMedia {
                state: Some(state),
                ..CallMedia::default()
            },
            moved: false,
        };
        let connected = up(EngineState::Connected { secured: true });
        let mut c = DmCalls::new();
        let again = |c: &DmCalls, users: &[i64], held: &CallStatus| {
            let r = roster(users);
            let v = c.view(sid(1), &dm(&[2]), Some(uid(1)), Some(&r), held);
            matches!(v, DmCallView::Connected { can_ring_again, .. } if can_ring_again)
        };
        assert!(again(&c, &[1], &connected));
        assert!(!again(&c, &[1, 2], &connected), "they are there");
        assert!(!again(&c, &[1], &here(1, DM)), "not in it yet");
        assert!(!again(&c, &[1], &up(EngineState::Connecting)));
        // The first ring waits for the call: there is nothing to repeat.
        let first = c.try_ring();
        assert!(!again(&c, &[1], &connected));
        c.end_try(first);
        assert!(again(&c, &[1], &connected));
    }

    #[test]
    fn the_newest_ring_of_all_servers_shows_and_goes_with_its_session() {
        let now = Instant::now();
        let later = now + std::time::Duration::from_secs(5);
        let with = |until| CallsView {
            incoming: Some(ring(until)),
            waiting: Arc::from([ch(DM)]),
            ..CallsView::default()
        };
        let mut c = calls(1, with(now));
        c.apply(&changed(2, with(later)));
        assert_eq!(c.incoming().unwrap().0, sid(2));
        assert!(c.waiting(sid(2), ch(DM)) && !c.waiting(sid(2), ch(1)));
        assert!(!c.apply(&changed(2, with(later))), "the same again");
        assert!(c.apply(&Delta {
            session_id: sid(2),
            rev: Rev::default(),
            kind: DeltaKind::SessionEnded,
        }));
        assert_eq!(c.incoming().unwrap().0, sid(1));
    }
}
