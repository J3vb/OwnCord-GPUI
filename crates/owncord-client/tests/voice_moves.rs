//! The server moves the user to another voice channel: a moderator did, or
//! they joined a hub that makes a room. Under paused tokio time (G-120).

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
    A, ch, connected, connects, held, notices, params, refused, server, start, uid, until,
};
use std::time::Duration;

use owncord_client::{CallStatus, ClientTimings, VoiceNotice};
use owncord_proto::WsErrorCode;
use owncord_voice_api::{CallOwnership, test_security};
use serde_json::json;

/// A server move (a `voice_leave` for the user, then `voice_moved`) rejoins
/// the new channel with one ordinary `voice_join`.
#[tokio::test(start_paused = true)]
async fn a_server_move_rejoins_the_new_channel_once() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.hold_voice_tokens = true);
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    server.inject(
        &json!({"type": "voice_moved", "payload": {"to_channel_id": 12, "by_user_id": 3}})
            .to_string(),
    );
    let moving = CallStatus::Joining {
        session: sid,
        channel: ch(12),
        moved: true,
        resumes: Default::default(),
    };
    until("joining 12", || *h.call_status().borrow() == moving).await;
    server.release_voice_tokens();
    until(
        "held in 12",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(12)),
    )
    .await;
    assert!(matches!(
        *h.call_status().borrow(),
        CallStatus::Held { moved: true, .. }
    ));
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 2);
    assert_eq!(joins[1]["payload"]["channel_id"], 12);
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(connects(&engine), 2);
    assert_eq!(
        notices(&h),
        [VoiceNotice::Moved {
            session: sid,
            to: ch(12),
            by: Some(uid(3)),
            afk: false
        }]
    );
    h.shutdown().await;
}

/// A `voice_moved` long after the server ended the call is about no call
/// here: nothing is joined.
#[tokio::test(start_paused = true)]
async fn a_late_server_move_joins_nothing() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("the call ended", || h.ownership(sid) == CallOwnership::None).await;
    tokio::time::sleep(Duration::from_secs(16)).await;
    server.inject(
        &json!({"type": "voice_moved", "payload": {"to_channel_id": 12, "by_user_id": 3}})
            .to_string(),
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 1);
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert!(notices(&h).is_empty());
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
