//! Joining and switching channels: clicks before an answer, refused and
//! unanswered joins, join-to-create hubs, a full command queue. The session
//! reaches the fake server in memory under paused tokio time (G-120).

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
    A, B, ch, connected, connects, fill_commands, held, notices, params, refused, server, start,
    uid, until,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::{CallStatus, ClientError, ClientTimings, JOIN_ANSWER_WAIT};
use owncord_core::VoiceSignal;
use owncord_proto::WsErrorCode;
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceDirective, test_security};
use secrecy::SecretString;
use serde_json::json;
use tokio::time::Instant;

/// Two clicks before the first is answered: the server grants the first
/// channel and refuses the second. The user is in neither, here and on the
/// server, whether a call was held before or not.
#[tokio::test(start_paused = true)]
async fn a_granted_join_whose_successor_is_refused_is_left() {
    for (holds, second) in [(false, 12), (true, 12), (true, 10)] {
        let server = server();
        let (client, engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = if holds {
            held(&server, &h).await
        } else {
            let sid = h.connect(params(&server, A)).await.unwrap();
            connected(&h, sid).await;
            h.set_voice_security(sid, test_security(uid(7))).unwrap();
            sid
        };
        // Back to the held channel too, which now has a password.
        server.script(|s| s.voice_passwords = vec![(second, "tulip")]);
        h.join_voice(sid, ch(11)).unwrap();
        h.join_voice(sid, ch(second)).unwrap();
        until("left on the server", || {
            server.client_frames_of(A, "voice_leave").len() == 1
        })
        .await;
        until("nothing left", || {
            server.call_of_token(A).is_none() && h.ownership(sid) == CallOwnership::None
        })
        .await;
        assert_eq!(*h.call_status().borrow(), CallStatus::Idle);
        assert_eq!(connects(&engine), usize::from(holds));
        assert_eq!(
            notices(&h),
            [refused(sid, second, Some(WsErrorCode::PasswordRequired))]
        );
        h.shutdown().await;
    }
}

/// Away and back before the first answer: the first token is the first
/// join's, and the call is the last one's.
#[tokio::test(start_paused = true)]
async fn clicking_away_and_back_before_an_answer_joins_the_last_click() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    let last = h.join_voice(sid, ch(10)).unwrap();
    until("asked", || {
        server.client_frames_of(A, "voice_join").len() == 3
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == last),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// Away to a full channel and back before any answer: the server is still
/// in the first join's channel and answers the last one `ALREADY_JOINED`.
/// The first token is the call.
#[tokio::test(start_paused = true)]
async fn back_from_a_refused_channel_before_an_answer_keeps_the_call() {
    let server = server();
    server.script(|s| s.refuse_joins = vec![(11, "CHANNEL_FULL")]);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    let last = h.join_voice(sid, ch(10)).unwrap();
    until("asked", || {
        server.client_frames_of(A, "voice_join").len() == 3
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == last),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(server.call_of_token(A), Some(10));
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// A double click on a channel: one join, and no refusal for the second.
#[tokio::test(start_paused = true)]
async fn a_second_click_before_the_answer_sends_no_second_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    let first = h.join_voice(sid, ch(10)).unwrap();
    assert_eq!(h.join_voice(sid, ch(10)).unwrap(), first);
    until("asked", || {
        !server.client_frames_of(A, "voice_join").is_empty()
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == first),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 1);
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// Out of a call, a join of another channel is one `voice_join`: the call
/// goes on until the server grants the new channel, and a refusal (here a
/// full channel, then a password) leaves it as it was.
#[tokio::test(start_paused = true)]
async fn a_refused_switch_keeps_the_call() {
    let server = server();
    server.script(|s| {
        s.refuse_joins = vec![(11, "CHANNEL_FULL")];
        s.voice_passwords = vec![(12, "open sesame")];
    });
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(before) = h.ownership(sid) else {
        panic!("held")
    };
    h.join_voice(sid, ch(11)).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.join_voice(sid, ch(12)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.ownership(sid), CallOwnership::HeldHere(before));
    assert!(
        matches!(&*h.call_status().borrow(), CallStatus::Held { owner, .. } if *owner == before)
    );
    assert_eq!(server.call_of_token(A), Some(10));
    assert_eq!(connects(&engine), 1);

    h.join_voice_with_password(sid, ch(12), SecretString::from("open sesame"))
        .unwrap();
    until(
        "held in 12",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(12)),
    )
    .await;
    assert_eq!(connects(&engine), 2);
    assert!(engine.directives().iter().any(|d| matches!(d,
        VoiceDirective::Disconnect { owner, reason: DisconnectReason::UserLeft }
            if *owner == before)));
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(
        notices(&h),
        [
            refused(sid, 11, Some(WsErrorCode::ChannelFull)),
            refused(sid, 12, Some(WsErrorCode::PasswordRequired)),
        ]
    );
    h.shutdown().await;
}

/// A join the server never answers is given up after a while: with a
/// `voice_leave` when no call is held, without one when that call goes on.
#[tokio::test(start_paused = true)]
async fn an_unanswered_join_is_given_up() {
    let server = server();
    server.script(|s| s.swallow_joins = true);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let start = Instant::now();
    h.join_voice(sid, ch(10)).unwrap();
    until("given up", || *h.call_status().borrow() == CallStatus::Idle).await;
    assert!(start.elapsed() >= JOIN_ANSWER_WAIT);
    until("left", || {
        server.client_frames_of(A, "voice_leave").len() == 1
    })
    .await;

    server.script(|s| s.swallow_joins = false);
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    server.script(|s| s.swallow_joins = true);
    h.join_voice(sid, ch(11)).unwrap();
    tokio::time::sleep(JOIN_ANSWER_WAIT * 2).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)));
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        notices(&h),
        [refused(sid, 10, None), refused(sid, 11, None)]
    );
    h.shutdown().await;
}

/// A call on one server ends, with a `voice_leave`, only once the other
/// server grants the user's new join.
#[tokio::test(start_paused = true)]
async fn a_switch_to_another_server_leaves_the_old_call_once_granted() {
    let (one, two) = (server(), server());
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let first = held(&one, &h).await;
    let second = h.connect(params(&two, B)).await.unwrap();
    connected(&h, second).await;
    h.set_voice_security(second, test_security(uid(7))).unwrap();
    two.script(|s| s.refuse_joins = vec![(10, "CHANNEL_FULL")]);
    h.join_voice(second, ch(10)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(matches!(h.ownership(first), CallOwnership::HeldHere(_)));
    assert_eq!(one.call_of_token(A), Some(10));

    two.script(|s| s.refuse_joins.clear());
    h.join_voice(second, ch(10)).unwrap();
    until("held on the second", || {
        matches!(h.ownership(second), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(h.ownership(first), CallOwnership::None);
    until("left the first", || one.call_of_token(A).is_none()).await;
    assert_eq!(two.call_of_token(B), Some(10));
    assert_eq!(connects(&engine), 2);
    h.shutdown().await;
}

/// A join-to-create hub is answered with `voice_moved` (reason
/// `temp_room`) and no token: the client joins the room with one ordinary
/// `voice_join` and holds the call there.
#[tokio::test(start_paused = true)]
async fn a_join_to_create_hub_joins_the_temp_room() {
    let server = server();
    server.script(|s| s.join_to_create = vec![(20, 31)]);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(20)).unwrap();
    until(
        "held in the room",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)),
    )
    .await;
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 2);
    assert_eq!(joins[0]["payload"]["channel_id"], 20);
    assert_eq!(joins[0]["payload"]["user_initiated"], true);
    assert_eq!(joins[1]["payload"]["channel_id"], 31);
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    assert_eq!(connects(&engine), 1);
    assert_eq!(server.call_of_token(A), Some(31));
    assert!(notices(&h).is_empty(), "the user asked for this move");
    h.shutdown().await;
}

/// The same out of a held call: it goes on until the room is granted, and
/// a hub that sends the user to the room they are in changes nothing.
#[tokio::test(start_paused = true)]
async fn a_join_to_create_hub_keeps_the_call_until_the_room_is_granted() {
    let server = server();
    server.script(|s| {
        s.join_to_create = vec![(20, 31)];
        s.refuse_joins = vec![(31, "CHANNEL_FULL")];
    });
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    h.join_voice(sid, ch(20)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)));
    server.script(|s| s.refuse_joins.clear());
    h.join_voice(sid, ch(20)).unwrap();
    until(
        "held in the room",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)),
    )
    .await;
    h.join_voice(sid, ch(20)).unwrap();
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)));
    assert_eq!(connects(&engine), 2);
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(
        notices(&h),
        [refused(sid, 31, Some(WsErrorCode::ChannelFull))]
    );
    h.shutdown().await;
}

/// A join that finds the session's command queue full answers `Busy` and
/// leaves the held call as it was.
#[tokio::test(start_paused = true)]
async fn a_busy_join_keeps_the_held_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let before = engine.directives().len();
    fill_commands(&h, sid);
    assert!(matches!(h.join_voice(sid, ch(11)), Err(ClientError::Busy)));
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    assert_eq!(
        engine.directives().len(),
        before,
        "nothing reached the engine"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(server.call_of_token(A), Some(10));
    h.shutdown().await;
}

/// A join that finds the session's command queue full answers `Busy` and
/// keeps the outstanding join: its token is still accepted.
#[tokio::test(start_paused = true)]
async fn a_busy_join_keeps_the_outstanding_join() {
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
    fill_commands(&h, sid);
    assert!(matches!(h.join_voice(sid, ch(11)), Err(ClientError::Busy)));
    tokio::time::sleep(Duration::from_millis(50)).await;
    server.release_voice_tokens();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        h.voice()
            .counters()
            .stray_tokens
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    h.shutdown().await;
}

/// A server-side leave on one session expects a `voice_moved` to rejoin;
/// a join on another session in the meantime supersedes it, so a late
/// `voice_moved` on the first session takes nothing from the second.
#[tokio::test(start_paused = true)]
async fn a_join_elsewhere_supersedes_an_expected_move() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let a = held(&server, &h).await;
    let b = h.connect(params(&server, B)).await.unwrap();
    connected(&h, b).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended on a", || h.ownership(a) == CallOwnership::None).await;
    h.set_voice_security(b, test_security(uid(7))).unwrap();
    h.join_voice(b, ch(11)).unwrap();
    until(
        "held on b",
        || matches!(h.ownership(b), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    server.inject_to(
        A,
        &json!({"type": "voice_moved", "payload": {"to_channel_id": 12}}).to_string(),
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "no rejoin on a"
    );
    assert!(matches!(h.ownership(b), CallOwnership::HeldHere(o) if o.channel == ch(11)));
    assert_eq!(server.call_of_token(B), Some(11));
    h.shutdown().await;
}

/// A lossy resync with a join outstanding gives the join up with a
/// `voice_leave`; its token, if one comes, never reaches the engine.
#[tokio::test(start_paused = true)]
async fn a_lossy_resync_gives_up_an_outstanding_join() {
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
    h.voice().on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: true,
        },
    );
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(connects(&engine), 0);
    assert_eq!(notices(&h), [refused(sid, 10, None)]);
    h.shutdown().await;
}

/// A join of another channel keeps showing the held call until the server
/// takes the user over, and never shows idle.
#[tokio::test(start_paused = true)]
async fn a_switch_to_another_channel_never_shows_idle() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let mut status = h.call_status();
    status.borrow_and_update();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let recorder = tokio::spawn(async move {
        while status.changed().await.is_ok() {
            let s = status.borrow_and_update().clone();
            log.lock().unwrap().push(s);
        }
    });
    h.join_voice(sid, ch(11)).unwrap();
    assert!(matches!(&*h.call_status().borrow(),
        CallStatus::Held { owner, .. } if owner.channel == ch(10)));
    until("held in 11", || {
        matches!(&*h.call_status().borrow(), CallStatus::Held { owner, .. } if owner.channel == ch(11))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    recorder.abort();
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(!seen.contains(&CallStatus::Idle), "{seen:?}");
    h.shutdown().await;
}
