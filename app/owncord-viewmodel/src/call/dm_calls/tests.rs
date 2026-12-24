//! Tests of `calls`.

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

/// A ring is one DM's, on one server.
#[test]
fn a_call_rings_in_its_own_dm() {
    let view = CallsView {
        incoming: Some(ring(Instant::now())),
        ..CallsView::default()
    };
    let mut c = calls(1, view);
    assert!(c.rings_in(sid(1), ch(DM)));
    assert!(!c.rings_in(sid(1), ch(DM + 1)), "another DM");
    assert!(!c.rings_in(sid(2), ch(DM)), "the same DM id elsewhere");
    c.apply(&changed(1, CallsView::default()));
    assert!(!c.rings_in(sid(1), ch(DM)), "it is over");
}
