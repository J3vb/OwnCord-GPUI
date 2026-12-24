//! A moderator moves the user to another voice channel.

use super::*;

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
