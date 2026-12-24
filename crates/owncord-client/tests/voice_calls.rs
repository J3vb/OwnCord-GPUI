//! The call a client holds: ownership across devices (edge case 2), teardown
//! with an in-flight `voice_token`, restart and drop rejoins, ending calls
//! the server ended. The session reaches the fake server in memory under
//! paused tokio time (G-120).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use common::{
    A, B, ch, connected, connects, disconnected, filler, held, notices, own_row, params, refused,
    removed_by_server, server, start, uid, until,
};
use std::sync::Arc;
use std::time::Duration;

use owncord_client::{
    CallStatus, ClientError, ClientTimings, JOIN_ANSWER_WAIT, LOST_SETTLE, REFRESH_EVERY,
    REFRESH_GAP, TeardownKind, VoiceNotice,
};
use owncord_core::{DeltaKind, VoiceSignal};
use owncord_proto::WsErrorCode;
use owncord_proto::payloads::{CallEnd, VoiceQuality, VoiceStateRow};
use owncord_testserver::MOVED;
use owncord_voice_api::{
    CallOwnership, DisconnectReason, EngineState, VoiceDirective, VoiceError, VoiceInboundEvent,
    VoiceOutput, VoiceOutputKind, test_security,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::time::Instant;

/// Edge case 2: this client and another device of the same user are both
/// connected. Joining voice on one moves the call; the other shows "in a
/// call on another device" and never rejoins on its own.
#[tokio::test(start_paused = true)]
async fn edge_case_2_call_moves_between_devices_without_rejoin() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let mut other = server.virtual_device(B);

    // The other device joins: this client sees the call elsewhere.
    other.send(
        "voice_join",
        json!({"channel_id": 10, "user_initiated": true}),
    );
    until("elsewhere", || {
        h.ownership(sid) == CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    })
    .await;
    assert_eq!(connects(&engine), 0);

    // "Move call here": a user click. No identity yet: nothing is joined.
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held here", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(connects(&engine), 1);
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 1);
    assert_eq!(joins[0]["payload"]["user_initiated"], true);
    let moved = other
        .received()
        .into_iter()
        .any(|f| f["type"] == "voice_disconnected" && f["payload"]["reason"] == MOVED);
    assert!(moved, "the other device was told the call moved");
    assert_eq!(other.call(), None);

    // The other device takes the call back.
    other.send(
        "voice_join",
        json!({"channel_id": 10, "user_initiated": true}),
    );
    until("moved away", || {
        h.ownership(sid) == CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    })
    .await;
    let disconnected = engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::MovedToOtherDevice,
                ..
            }
        )
    });
    assert!(disconnected, "the engine left the room");
    assert_eq!(other.call(), Some(10));
    assert_eq!(
        *h.call_status().borrow(),
        CallStatus::Idle,
        "the voice panel closes"
    );

    // Both stay connected, and nothing rejoins: not over time, not after a
    // reconnect of this client.
    tokio::time::sleep(Duration::from_secs(90)).await;
    server.cut_token(A);
    tokio::time::sleep(Duration::from_secs(1)).await;
    connected(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(server.authed(), 2);
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "no rejoin"
    );
    assert!(
        server.client_frames_of(A, "voice_leave").is_empty(),
        "never left a call held elsewhere"
    );
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        h.ownership(sid),
        CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    );
    assert_eq!(other.call(), Some(10));
    h.shutdown().await;
}

/// Teardown while a `voice_token` is in flight: the token never reaches
/// the engine, the join the server already served is ended with one
/// `voice_leave`, every task is joined, the barrier is last, and the next
/// session of the profile waits for the barrier's acknowledgement.
#[tokio::test(start_paused = true)]
async fn teardown_with_an_in_flight_voice_token() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_secs(1),
        ..ClientTimings::default()
    };
    let (client, engine) = start(timings);
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("join written", || {
        server.client_frames_of(A, "voice_join").len() == 1
    })
    .await;

    // The token leaves the server, then teardown starts before it is read.
    server.release_voice_tokens();
    let started = Instant::now();
    let report = h.teardown(sid, TeardownKind::SignOut).await;
    assert!(
        started.elapsed() <= Duration::from_secs(4),
        "bounded by the deadlines"
    );
    assert!(!report.leave_owed, "the leave went out on the open socket");
    assert_eq!(
        connects(&engine),
        0,
        "the late token never reached the engine"
    );
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert!(matches!(
        h.connection_state(sid),
        Err(ClientError::NoSession)
    ));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(connects(&engine), 0);

    // The barrier is the last group of the session.
    let groups = h.deltas().take_all();
    let last = groups.iter().rev().find(|g| g.session_id == sid).unwrap();
    assert!(matches!(last.deltas[0].kind, DeltaKind::SessionEnded));

    // A new session of the same profile waits for the acknowledgement.
    assert!(matches!(
        h.connect(params(&server, A)).await,
        Err(ClientError::BarrierPending)
    ));
    h.ack_session_ended(sid);
    let next = h.connect(params(&server, A)).await.unwrap();
    connected(&h, next).await;
    h.shutdown().await;
}

/// Teardown with the call held here sends `voice_leave` over the open
/// socket before the close, and the engine leaves the room.
#[tokio::test(start_paused = true)]
async fn teardown_with_a_held_call_leaves_first() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(!report.leave_owed);
    assert!(!report.aborted);
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    let left = engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::SessionEnded,
                ..
            }
        )
    });
    assert!(left);
    h.shutdown().await;
}

/// After a `server_restart` drop, a call held here rejoins with one
/// ordinary `voice_join` (no `user_initiated`).
#[tokio::test(start_paused = true)]
async fn a_held_call_rejoins_once_after_a_server_restart() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoined", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    until("held again", || connects(&engine) == 2).await;
    let joins = server.client_frames_of(A, "voice_join");
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        2,
        "exactly one rejoin"
    );
    assert!(
        server.client_frames_of(A, "voice_leave").is_empty(),
        "a rejoin is one voice_join, no voice_leave"
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.shutdown().await;
}

/// The user leaves before the `voice_token` arrives: the join is given up
/// with a `voice_leave`, so the server does not keep a call nobody holds,
/// and the late token never reaches the engine.
#[tokio::test(start_paused = true)]
async fn leaving_before_the_token_arrives_ends_the_join_on_the_server() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    h.leave_voice(sid);
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(
        connects(&engine),
        0,
        "the late token never reached the engine"
    );
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(
        h.voice()
            .counters()
            .stray_tokens
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    h.shutdown().await;
}

/// A `voice_leave` broadcast for this user in the held channel means the
/// server ended the call: the engine leaves, ownership clears, and no
/// `voice_leave` is sent back.
#[tokio::test(start_paused = true)]
async fn a_held_call_ends_on_a_voice_leave_for_this_user() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    assert!(removed_by_server(&engine));
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    h.shutdown().await;
}

/// The socket was away longer than the server keeps a call: the roster of
/// the full resync no longer lists this user, and the client joins again,
/// once, with a join the user did not ask for. One the server refuses (a
/// kick meanwhile) ends the call, and the user is told.
#[tokio::test(start_paused = true)]
async fn a_call_lost_while_the_socket_was_away_is_joined_again() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.force_full = true);
    // The fake keeps no membership across a reconnect.
    server.cut_token(A);
    until("joined again", || {
        connects(&engine) == 2 && matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 2);
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    assert_eq!(server.call_of_token(A), Some(10));

    server.script(|s| {
        s.force_full = true;
        s.refuse_joins = vec![(10, "FORBIDDEN")];
    });
    server.cut_token(A);
    until("ended", || {
        server.client_frames_of(A, "voice_join").len() == 3
            && h.ownership(sid) == CallOwnership::None
            && *h.call_status().borrow() == CallStatus::Idle
    })
    .await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let why = CallEnd::Refused(WsErrorCode::Forbidden);
    assert_eq!(notices(&h), [disconnected(sid, 10, why)]);
    h.shutdown().await;
}

/// The same for a socket that resumed by replay: it brings the user's own
/// `voice_leave`. Once the socket is settled, such a leave ends the call.
#[tokio::test(start_paused = true)]
async fn a_replayed_leave_of_the_held_call_joins_again() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.cut_token(A);
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("joined again", || {
        connects(&engine) == 2 && matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 2);
    assert!(notices(&h).is_empty());
    h.shutdown().await;
}

/// A kick that was replayed is followed by its reason: the rejoin already
/// on its way is given up, and the user is told once.
#[tokio::test(start_paused = true)]
async fn a_kick_met_after_a_drop_ends_the_rejoin() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.swallow_joins = true);
    server.cut_token(A);
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("rejoin sent", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    server.inject_to(
        A,
        &json!({"type": "voice_disconnected", "payload": {"channel_id": 10, "reason": "Out"}})
            .to_string(),
    );
    until("idle", || *h.call_status().borrow() == CallStatus::Idle).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::Unsaid)]);
    h.shutdown().await;
}

/// While the socket was away the user moved the call to another device: the
/// replay brings the `voice_leave` first. It is not taken back, whether the
/// other device's `voice_state` or the notice of the move follows. Without
/// the leave that `voice_state` ends the call too, but not one sent again.
#[tokio::test(start_paused = true)]
async fn a_call_moved_to_another_device_during_a_drop_is_not_taken_back() {
    for (left, told) in [(true, false), (true, true), (false, false)] {
        let server = server();
        let (client, engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = held(&server, &h).await;
        let me = json!({"channel_id": 11, "user_id": 7, "username": "me"});
        server.cut_token(A);
        if left {
            server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
        } else {
            server.broadcast("voice_state", me.clone());
            tokio::time::sleep(LOST_SETTLE * 10).await;
            assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
        }
        if told {
            until("resumed", || server.auth_count() == 2).await;
            server.inject_to(
                A,
                &json!({"type": "voice_disconnected",
                    "payload": {"channel_id": 10, "reason": MOVED}})
                .to_string(),
            );
        } else {
            server.broadcast("voice_state", me);
        }
        let channel = ch(if told { 10 } else { 11 });
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel };
        until("elsewhere", || h.ownership(sid) == elsewhere).await;
        tokio::time::sleep(LOST_SETTLE * 10).await;
        assert_eq!(server.client_frames_of(A, "voice_join").len(), 1);
        assert!(server.client_frames_of(A, "voice_leave").is_empty());
        assert_eq!(connects(&engine), 1);
        assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::OtherDevice)]);
        h.shutdown().await;
    }
}

/// A server closed while its connection is down: the leave it owes goes
/// with the next sign-in to it.
#[tokio::test(start_paused = true)]
async fn a_leave_owed_at_teardown_goes_with_the_next_sign_in() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)),
    )
    .await;
    server.cut_token(A);
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(report.leave_owed, "{report:?}");
    h.ack_session_ended(sid);
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    until("left", || {
        server.client_frames_of(A, "voice_leave").len() == 1
    })
    .await;
    h.shutdown().await;
}

/// A join given up as unanswered is granted after all: the server left the
/// held call for it, so nothing is held any more.
#[tokio::test(start_paused = true)]
async fn a_grant_that_comes_too_late_ends_the_held_call_too() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(11)).unwrap();
    until("both ended", || {
        server.call_of_token(A) == Some(11) && h.ownership(sid) == CallOwnership::None
    })
    .await;
    tokio::time::sleep(JOIN_ANSWER_WAIT * 2).await;
    server.release_voice_tokens();
    until("left", || server.call_of_token(A).is_none()).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}

/// The leave of an earlier stay in a channel, arriving once the user is
/// back in it, is not about the call they hold.
#[tokio::test(start_paused = true)]
async fn a_late_leave_of_an_earlier_stay_keeps_the_new_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let left = || VoiceSignal::Left {
        channel: ch(10),
        user: uid(7),
    };
    // Out and in again: the token is here before the old stay's leave.
    server.script(|s| s.silent_leaves = true);
    h.leave_voice(sid);
    h.join_voice(sid, ch(10)).unwrap();
    until("held again", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    h.voice().on_signal(sid, left());
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.voice().on_signal(sid, left());
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}

/// The user's own row in the channel they just switched from can come behind
/// the switch, until the `voice_leave` there; the same row after that is a
/// call on another device. So it is for a call a new socket still had.
#[tokio::test(start_paused = true)]
async fn a_late_row_of_the_channel_left_keeps_the_new_call() {
    for new_socket in [false, true] {
        let server = server();
        let (client, _engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = held(&server, &h).await;
        if new_socket {
            let ready = VoiceSignal::Ready {
                me: uid(7),
                roster: vec![own_row(false, false)],
                after_restart: false,
                complete: true,
                away: Duration::ZERO,
            };
            h.voice().on_signal(sid, ready);
        }
        server.script(|s| s.swallow_joins = true);
        let granted = VoiceSignal::Token {
            channel: ch(11),
            request: Some(h.join_voice(sid, ch(11)).unwrap()),
            url: "/livekit".into(),
            direct_url: None,
            token: SecretString::from("lk-token"),
            key_holder: true,
        };
        h.voice().on_signal(sid, granted);
        let in_11 =
            || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11));
        assert!(in_11());
        let late = || VoiceSignal::State(own_row(true, false));
        h.voice().on_signal(sid, late());
        assert!(in_11(), "new socket: {new_socket}");
        let (channel, user) = (ch(10), uid(7));
        h.voice()
            .on_signal(sid, VoiceSignal::Left { channel, user });
        assert!(in_11());
        h.voice().on_signal(sid, late());
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel };
        assert_eq!(h.ownership(sid), elsewhere);
        assert_eq!(notices(&h), [disconnected(sid, 11, CallEnd::OtherDevice)]);
        h.shutdown().await;
    }
}

/// An engine that gives up the call ends it here and on the server, so the
/// user is no silent member (or key holder) of the channel; the user is
/// told why. During a switch no `voice_leave` goes out that could end what
/// the new join is granted, only one if it is refused.
#[tokio::test(start_paused = true)]
async fn a_call_the_engine_gives_up_is_left_on_the_server() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let give_up = |owner, error| {
        let engine = engine.clone();
        async move {
            let ended = EngineState::Disconnected(DisconnectReason::ConnectionLost);
            for kind in [VoiceOutputKind::Error(error), VoiceOutputKind::State(ended)] {
                engine.emit(VoiceOutput { owner, kind }).await.unwrap();
            }
        }
    };
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let no_key = VoiceError::E2ee(owncord_voice_api::E2eeFailure::NoRoomKey);
    give_up(owner, no_key.clone()).await;
    until("left on the server", || server.call_of_token(A).is_none()).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);

    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.script(|s| s.swallow_joins = true);
    let request = h.join_voice(sid, ch(11)).unwrap();
    give_up(owner, VoiceError::Connect).await;
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    h.voice().on_signal(
        sid,
        VoiceSignal::JoinFailed {
            request,
            code: Some(WsErrorCode::ChannelFull),
            sent: true,
            retry_after: None,
        },
    );
    until("left on the server", || server.call_of_token(A).is_none()).await;
    let failed = |error| VoiceNotice::Failed {
        session: sid,
        channel: ch(10),
        error,
        was_connected: false,
    };
    assert_eq!(
        notices(&h),
        [
            failed(no_key),
            failed(VoiceError::Connect),
            refused(sid, 11, Some(WsErrorCode::ChannelFull)),
        ]
    );
    h.shutdown().await;
}

/// The access token is refreshed every four minutes while a call is held,
/// and soon after the socket was away; one the server does not answer is
/// asked for again a minute later.
#[tokio::test(start_paused = true)]
async fn the_access_token_of_a_held_call_is_refreshed() {
    let server = server();
    server.script(|s| s.voice_bitrate = Some(128_000));
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let tokens = || {
        let list = engine.directives();
        list.iter()
            .filter(|d| {
                matches!(d, VoiceDirective::RefreshToken { token, .. }
                    if token.0.expose_secret() == "lk-token-2")
            })
            .count()
    };
    let asked = || server.client_frames_of(A, "voice_token_refresh").len();
    until("the server's bit rate", || {
        engine.directives().iter().any(|d| {
            matches!(
                d,
                VoiceDirective::SetMicBitrate {
                    bitrate: 128_000,
                    ..
                }
            )
        })
    })
    .await;
    let CallStatus::Held { media, .. } = h.voice().call_status() else {
        panic!("no call");
    };
    assert_eq!(media.sound, Some((128_000, VoiceQuality::High)));
    tokio::time::sleep(REFRESH_EVERY - Duration::from_secs(1)).await;
    assert_eq!(asked(), 0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!((asked(), tokens()), (1, 1));
    tokio::time::sleep(REFRESH_EVERY).await;
    assert_eq!((asked(), tokens()), (2, 2));

    // A resumed socket keeps the membership on a real server; the fake
    // does not, so it leaves this refresh unanswered.
    server.cut_token(A);
    tokio::time::sleep(REFRESH_GAP + Duration::from_secs(5)).await;
    connected(&h, sid).await;
    assert_eq!(asked(), 3, "not before the server takes one");
    tokio::time::sleep(REFRESH_GAP).await;
    assert_eq!((asked(), tokens()), (4, 2), "asked again");
    assert_eq!(connects(&engine), 1);
    h.leave_voice(sid);
    tokio::time::sleep(REFRESH_EVERY * 2).await;
    assert_eq!(asked(), 4, "no call, no refresh");
    h.shutdown().await;
}

/// A `voice_leave` that found the session's command queue full is not
/// lost: it is queued at the next chance (here teardown) and written.
#[tokio::test(start_paused = true)]
async fn a_leave_that_found_the_queue_full_is_sent_later() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    // Nothing awaits here, so the session task cannot drain the queue.
    let session = h.session(sid).unwrap();
    while session.command(filler()).is_ok() {}
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(!report.leave_owed, "{report:?}");
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(connects(&engine), 0);
    h.shutdown().await;
}

/// The user leaves while the rejoin after a `server_restart` waits for its
/// token: the rejoin is given up with a `voice_leave`, and the late token
/// never reaches the engine.
#[tokio::test(start_paused = true)]
async fn a_leave_during_the_restart_rejoin_ends_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.hold_voice_tokens = true);
    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoin written", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    h.leave_voice(sid);
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(
        connects(&engine),
        1,
        "the late token never reached the engine"
    );
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 2);
    h.shutdown().await;
}

/// A resync that stands in for dropped call signals ends a held call the
/// roster no longer lists; a plain resync leaves it to the roster.
#[tokio::test(start_paused = true)]
async fn a_lossy_resync_reconciles_the_held_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    voice.on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: false,
        },
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    voice.on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: true,
        },
    );
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert!(removed_by_server(&engine));
    h.shutdown().await;
}

/// A `ready` whose roster could not be read in full and does not list the
/// user says nothing about the call held here. The engine hears of it all the
/// same: who else is not in it has left.
#[tokio::test(start_paused = true)]
async fn an_incomplete_roster_does_not_end_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let row = |user: i64| -> VoiceStateRow {
        serde_json::from_value(json!({"channel_id": 10, "user_id": user, "username": "u"})).unwrap()
    };
    let ready = |complete, roster| VoiceSignal::Ready {
        me: uid(7),
        roster,
        after_restart: false,
        complete,
        away: Duration::ZERO,
    };
    h.voice().on_signal(sid, VoiceSignal::State(row(2)));
    h.voice().on_signal(sid, VoiceSignal::State(row(9)));
    engine.take_directives();
    h.voice().on_signal(sid, ready(false, vec![row(2)]));
    let told = engine.take_directives();
    let roster = told.iter().find_map(|d| match d {
        VoiceDirective::Signal { event, .. } => Some(event),
        _ => None,
    });
    assert!(
        matches!(roster, Some(VoiceInboundEvent::Roster { participants, .. })
            if participants.iter().map(|p| p.user).eq([uid(2)]))
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.voice().on_signal(sid, ready(true, Vec::new()));
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}
