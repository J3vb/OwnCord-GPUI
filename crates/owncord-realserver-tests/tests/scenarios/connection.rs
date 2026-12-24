//! Two clients, a dropped and resumed connection, teardown, and why a
//! session ends.

use std::time::Duration;

use owncord_client::{Registration, SignOutApi, TeardownKind, register};
use owncord_core::{ConnectionState, DeltaKind, TerminalReason, WindowKey};
use owncord_transport::test_support::TcpRelay;
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceDirective};

use crate::harness::{
    Device, PASSWORD, Server, assert_strictly_increasing, password_sign_in, until,
};

/// Fan-out: two users on two clients. Each message is shown once on both;
/// the sender's local echo is reconciled in place into the server row, and
/// both windows end with the same rows in the same order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn fan_out_between_two_clients() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let general = seeded.general;
    let ta = server.transport(server.port).await;
    let tb = server.transport(server.port).await;
    let mut alice = Device::new("alice");
    let mut bob = Device::new("bob");
    alice
        .connect(ta.clone(), password_sign_in(&ta, "alice").await, general)
        .await;
    bob.connect(tb.clone(), password_sign_in(&tb, "bob").await, general)
        .await;

    let mut sent = Vec::new();
    for i in 0..4 {
        let (from, to) = if i % 2 == 0 {
            (&mut alice, &mut bob)
        } else {
            (&mut bob, &mut alice)
        };
        let text = format!("fan-out {i} from {}", from.name);
        from.pump();
        let before = from.groups.len();
        let local = from.send(general, &text).await;
        from.wait_delivered(general, &text).await;
        to.wait_delivered(general, &text).await;
        // Shown once on each side.
        assert_eq!(from.with_content(general, &text).len(), 1, "{text}");
        assert_eq!(to.with_content(general, &text).len(), 1, "{text}");
        // The echo became the server row in place.
        let row = from.with_content(general, &text).remove(0);
        assert_eq!(row.client_message_id, Some(local), "{text}");
        // The accumulator folds a window's message deltas into a later
        // snapshot of that window (a revalidation landing right after the
        // send), so the swap arrives as `EchoReconciled` or inside a
        // `WindowSnapshot`; either way one row was shown above.
        let after = from
            .groups
            .iter()
            .skip(before)
            .flat_map(|g| g.deltas.iter());
        let reconciled = after.clone().any(|d| {
            matches!(&d.kind, DeltaKind::EchoReconciled { local: l, row: r, .. }
                if *l == local && r.server_id() == row.server_id())
        });
        let resnapshot = after.into_iter().any(|d| {
            matches!(&d.kind, DeltaKind::WindowSnapshot { window, rows, .. }
                if *window == WindowKey(general)
                    && rows.iter().any(|r| r.server_id() == row.server_id()))
        });
        assert!(reconciled || resnapshot, "{text}: echo reconciled");
        sent.push(row.server_id().unwrap().get());
    }
    let a = alice.ids(general);
    let b = bob.ids(general);
    assert_eq!(a, sent);
    assert_eq!(b, sent);
    assert_strictly_increasing(&a);
    for d in [&alice, &bob] {
        d.assert_protocol_clean();
    }
    alice.shutdown().await;
    bob.shutdown().await;
}

/// Resume after a TCP drop (step-1 edge case 1): bob's connection is cut
/// without a close frame and kept away while alice sends; when it comes
/// back, every message is shown once, in order, with no gap. A second cut
/// lands in the middle of the next resume; the client retries with backoff
/// and the window is still whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn resume_after_a_tcp_drop() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let general = seeded.general;
    let relay = TcpRelay::start(([127, 0, 0, 1], server.port).into())
        .await
        .unwrap();
    let ta = server.transport(server.port).await;
    let tb = server.transport(relay.local_addr().port()).await;
    let mut alice = Device::new("alice");
    let mut bob = Device::new("bob");
    alice
        .connect(ta.clone(), password_sign_in(&ta, "alice").await, general)
        .await;
    bob.connect(tb.clone(), password_sign_in(&tb, "bob").await, general)
        .await;
    alice.send(general, "before the cut").await;
    bob.wait_delivered(general, "before the cut").await;

    for round in 0..2 {
        let accepted = relay.accepted();
        relay.set_down(true);
        relay.cut();
        let st = bob.h().connection_state(bob.sid()).unwrap();
        until("bob noticed the cut", || {
            !matches!(*st.borrow(), ConnectionState::Connected { .. })
        })
        .await;
        let mut texts = Vec::new();
        for i in 0..5 {
            let text = format!("while away {round}.{i}");
            alice.send(general, &text).await;
            alice.wait_delivered(general, &text).await;
            texts.push(text);
        }
        relay.set_down(false);
        if round == 1 {
            // Cut again as soon as the next connection is relayed: the
            // resume itself is interrupted.
            until("bob redials", || relay.accepted() > accepted).await;
            relay.cut();
        }
        bob.wait_connected().await;
        for text in &texts {
            bob.wait_delivered(general, text).await;
        }
        let want = alice.ids(general);
        until("bob's window matches alice's", || bob.ids(general) == want).await;
        assert_strictly_increasing(&want);
        for text in &texts {
            assert_eq!(bob.with_content(general, text).len(), 1, "{text}");
        }
    }
    assert!(
        relay.accepted() >= 4,
        "bob reconnected through the relay: {}",
        relay.accepted()
    );
    for d in [&alice, &bob] {
        d.assert_protocol_clean();
    }
    alice.shutdown().await;
    bob.shutdown().await;
}

/// The same user on two clients (step-1 edge case 2), signalling only:
/// both stay connected; joining voice on one moves the call there; the
/// other shows "in a call on another device" and never rejoins, not over
/// time and not after its own reconnect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn same_user_on_two_clients_moves_the_call() {
    let server = Server::start_with_voice().await;
    let seeded = server.seed().await;
    let (general, voice) = (seeded.general, seeded.voice);
    let relay = TcpRelay::start(([127, 0, 0, 1], server.port).into())
        .await
        .unwrap();
    let t1 = server.transport(relay.local_addr().port()).await;
    let t2 = server.transport(server.port).await;
    let mut one = Device::new("alice-1");
    let mut two = Device::new("alice-2");
    one.connect(t1.clone(), password_sign_in(&t1, "alice").await, general)
        .await;
    two.connect(t2.clone(), password_sign_in(&t2, "alice").await, general)
        .await;

    // Device one joins: it holds the call, device two sees it elsewhere.
    one.h().join_voice(one.sid(), voice).unwrap();
    until("one holds the call", || {
        matches!(one.ownership(), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(one.engine_connects(), 1);
    until("two sees the call elsewhere", || {
        two.ownership() == CallOwnership::ElsewhereOnAccount { channel: voice }
    })
    .await;
    assert_eq!(two.engine_connects(), 0);

    // "Move call here" on device two.
    two.h().join_voice(two.sid(), voice).unwrap();
    until("two holds the call", || {
        matches!(two.ownership(), CallOwnership::HeldHere(_))
    })
    .await;
    until("one sees the call elsewhere", || {
        one.ownership() == CallOwnership::ElsewhereOnAccount { channel: voice }
    })
    .await;
    let moved = one.engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::MovedToOtherDevice,
                ..
            }
        )
    });
    assert!(moved, "one's engine left the room because the call moved");

    // Nothing rejoins on device one: not over time, not after a reconnect.
    tokio::time::sleep(Duration::from_secs(3)).await;
    relay.cut();
    let st = one.h().connection_state(one.sid()).unwrap();
    until("one noticed the cut", || {
        !matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    one.wait_connected().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(one.connected() && two.connected(), "both stay connected");
    assert_eq!(one.engine_connects(), 1, "one never rejoined");
    assert_eq!(
        one.ownership(),
        CallOwnership::ElsewhereOnAccount { channel: voice }
    );
    assert!(matches!(two.ownership(), CallOwnership::HeldHere(_)));
    assert_eq!(two.engine_connects(), 1);
    for d in [&one, &two] {
        d.assert_protocol_clean();
    }
    one.shutdown().await;
    two.shutdown().await;
}

/// Teardown with an in-flight `voice_token`: the relay holds what the
/// server sends, so the token for device one's join is on its way when the
/// teardown starts (a control join first shows that the held reply carries
/// the token). The token never reaches the engine, the join is ended
/// on the server with `voice_leave` over the open socket (device two, the
/// same user, sees the call end), and the barrier is the session's last
/// delta.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn teardown_with_an_in_flight_voice_token() {
    let server = Server::start_with_voice().await;
    let seeded = server.seed().await;
    let (general, voice) = (seeded.general, seeded.voice);
    let relay = TcpRelay::start(([127, 0, 0, 1], server.port).into())
        .await
        .unwrap();
    let t1 = server.transport(relay.local_addr().port()).await;
    let t2 = server.transport(server.port).await;
    let mut one = Device::new("alice-1");
    let mut two = Device::new("alice-2");
    one.connect(t1.clone(), password_sign_in(&t1, "alice").await, general)
        .await;
    two.connect(t2.clone(), password_sign_in(&t2, "alice").await, general)
        .await;

    // Control: a join whose reply the relay held is served once released,
    // so what the relay holds after a join carries the token.
    relay.set_hold(true);
    one.h().join_voice(one.sid(), voice).unwrap();
    until("the reply is held", || relay.held_bytes() > 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(one.engine_connects(), 0, "held");
    relay.set_hold(false);
    until("one holds the call", || {
        matches!(one.ownership(), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(one.engine_connects(), 1);
    one.h().leave_voice(one.sid());
    until("the call ended", || {
        one.ownership() == CallOwnership::None && two.ownership() == CallOwnership::None
    })
    .await;

    // The same join again, now torn down while its token is held.
    relay.set_hold(true);
    one.h().join_voice(one.sid(), voice).unwrap();
    // The server served the join (device two sees the account in the
    // call) and the relay holds what it sent to device one.
    until("the server served the join", || {
        two.ownership() == CallOwnership::ElsewhereOnAccount { channel: voice }
    })
    .await;
    until("the reply is held", || relay.held_bytes() > 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let sid = one.sid();
    let h = one.h();
    let teardown = tokio::spawn(async move { h.teardown(sid, TeardownKind::SwitchServer).await });
    // Step 1 (gates closed) runs before the teardown's first await; then
    // let the held token arrive.
    tokio::time::sleep(Duration::from_millis(100)).await;
    relay.set_hold(false);
    let report = teardown.await.unwrap();
    assert!(!report.leave_owed, "the leave went out on the open socket");
    assert!(!report.aborted, "{report:?}");
    assert_eq!(
        one.engine_connects(),
        1,
        "the late token never reached the engine"
    );
    assert_eq!(one.ownership(), CallOwnership::None);
    until("the server ended the join", || {
        two.ownership() == CallOwnership::None
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(one.engine_connects(), 1);
    one.pump();
    let last = one
        .groups
        .iter()
        .rev()
        .find(|g| g.session_id == sid)
        .unwrap();
    assert!(matches!(last.deltas[0].kind, DeltaKind::SessionEnded));
    two.assert_protocol_clean();
    one.h().ack_session_ended(sid);
    one.client.handle().shutdown().await;
    two.shutdown().await;
}

/// Why a session ends for good reaches the client (UI-46): the same session
/// in another window, which the first can take back with its kept token; a
/// sign-out of that session elsewhere; and a ban.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn an_ended_session_says_why() {
    let server = Server::start().await;
    let t = server.transport(server.port).await;
    let (owner, invite) = server.set_up_owner(&t).await;
    let alice = Registration {
        username: "alice".to_owned(),
        password: PASSWORD.into(),
        invite: Some(invite.into()),
    };
    register(t.clone(), alice).await.unwrap();
    let general = {
        let list = t.get("/api/v1/channels", Some(&owner), None).await.unwrap();
        let list: serde_json::Value = serde_json::from_slice(&list).unwrap();
        let mut all = list.as_array().unwrap().iter();
        let text = all.find(|c| c["type"] == "text").unwrap();
        owncord_proto::ChannelId::new(text["id"].as_i64().unwrap()).unwrap()
    };
    // Close tab, with the end applied as the app's pump does.
    let close = async |d: &mut Device| {
        d.h().teardown(d.sid(), TeardownKind::SwitchServer).await;
        d.pump();
        d.h().ack_session_ended(d.sid());
    };
    let ended = |d: &Device, why: TerminalReason| d.state() == ConnectionState::Terminal(why);

    let token = password_sign_in(&t, "alice").await;
    let mut one = Device::new("alice-1");
    let mut two = Device::new("alice-2");
    one.connect(t.clone(), token.clone(), general).await;
    two.connect(t.clone(), token.clone(), general).await;
    until("one was replaced", || {
        ended(&one, TerminalReason::SessionReplaced)
    })
    .await;

    // "Use here": the ended session closes, the same token connects again.
    close(&mut one).await;
    one.connect(t.clone(), token.clone(), general).await;
    until("two was replaced", || {
        ended(&two, TerminalReason::SessionReplaced)
    })
    .await;

    let sign_out: &dyn SignOutApi = &*t;
    sign_out.logout(token).await.unwrap();
    until("one was signed out", || {
        ended(&one, TerminalReason::AuthFailed)
    })
    .await;

    let token = password_sign_in(&t, "alice").await;
    let me = t.get("/api/v1/auth/me", Some(&token), None).await.unwrap();
    let me: serde_json::Value = serde_json::from_slice(&me).unwrap();
    close(&mut two).await;
    two.connect(t.clone(), token, general).await;
    let ban = serde_json::json!({ "banned": true, "ban_reason": "test" });
    t.patch_json(
        &format!("/admin/api/users/{}", me["id"]),
        &ban,
        Some(&owner),
        None,
    )
    .await
    .unwrap();
    until("two was banned", || ended(&two, TerminalReason::Banned)).await;
    one.shutdown().await;
    two.shutdown().await;
}
