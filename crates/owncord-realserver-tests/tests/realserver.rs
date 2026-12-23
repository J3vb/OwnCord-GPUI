//! Real-server scenarios (section 12, integration row): `owncord-client`
//! against the OwnCord server built at the pinned commit, over real TLS
//! sockets and real time. Each test starts its own server.
//!
//! Every test is `#[ignore]`d so `cargo test --workspace` stays hermetic;
//! run them with `scripts/realserver.sh test` (or set `OWNCORD_SERVER_BIN`
//! and pass `--ignored`). Voice is signalling only: the server runs without
//! LiveKit and the client's engine is `FakeVoiceEngine`.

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

#[path = "scenarios/actions.rs"]
mod actions;
#[path = "scenarios/channels.rs"]
mod channels;
#[path = "scenarios/forums.rs"]
mod forums;
#[path = "scenarios/forward.rs"]
mod forward;
#[path = "scenarios/frames.rs"]
mod frames;
mod harness;
#[path = "scenarios/invites.rs"]
mod invites;
#[path = "scenarios/polls.rs"]
mod polls;
#[path = "scenarios/voice_messages.rs"]
mod voice_messages;

use std::time::Duration;

use harness::raw::RawClient;
use harness::{
    Device, PASSWORD, Server, assert_strictly_increasing, password_sign_in, post, totp, totp_step,
    until,
};
use owncord_client::{
    KeptSession, RegisterStep, Registration, SignInError, SignInStep, TeardownKind,
    check_kept_session, recover, register, sign_in,
};
use owncord_core::{ConnectionState, DeltaKind, TerminalReason, WindowKey};
use owncord_proto::RestErrorCode;
use owncord_proto::payloads::RegistrationMode;
use owncord_testserver::Shapes;
use owncord_transport::TransportError;
use owncord_transport::test_support::TcpRelay;
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceDirective};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;

/// Sign-in with a password, the TLS pin flow, and a connected session whose
/// `ready` carries the seeded channels. A wrong password is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn login() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;

    let wrong = sign_in(t.clone(), "alice".into(), "not-the-password-1!".into()).await;
    assert!(
        matches!(
            wrong,
            Err(SignInError {
                error: TransportError::Http { status: 401, .. },
                ..
            })
        ),
        "{wrong:?}"
    );

    let step = sign_in(t.clone(), "alice".into(), PASSWORD.into())
        .await
        .unwrap();
    let SignInStep::SignedIn(signed) = step else {
        panic!("alice has no TOTP: {step:?}");
    };
    assert_eq!(signed.user.as_ref().unwrap().username, "alice");

    let mut alice = Device::new("alice");
    alice.connect(t, signed.token, seeded.general).await;
    let mut names = Vec::new();
    until("channel tree", || {
        alice.pump();
        names = alice
            .view
            .channels
            .iter()
            .map(|c| (c.id, c.name.to_string()))
            .collect();
        names.iter().any(|(id, _)| *id == seeded.general)
            && names.iter().any(|(id, _)| *id == seeded.voice)
    })
    .await;
    until("general window", || {
        alice.pump();
        alice.view.windows.contains_key(&WindowKey(seeded.general))
    })
    .await;
    alice.assert_protocol_clean();
    alice.shutdown().await;
}

/// A new account: what the server says about itself first, a refused invite,
/// then an account by invite, which recovers with its recovery kit: the new
/// password signs in, the old one and the spent kit do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn register_then_recover() {
    const NEW_PASSWORD: &str = "Another-Passw0rd-42!";
    let server = Server::start().await;
    let t = server.transport(server.port).await;
    let (_owner, invite) = server.set_up_owner(&t).await;

    let info = t.server_info().await.unwrap();
    assert_eq!(info.protocol_epoch, Some(owncord_proto::PROTOCOL_EPOCH));
    assert_eq!(info.registration_mode, RegistrationMode::Invite);

    let registration = |code: &str| Registration {
        username: "nora".to_owned(),
        password: PASSWORD.into(),
        invite: Some(code.into()),
    };
    let refused = register(t.clone(), registration("not-an-invite"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            refused.error,
            TransportError::Http {
                status: 400,
                api_code: Some(RestErrorCode::InvalidCredentials)
            }
        ),
        "{refused:?}"
    );
    assert!(!refused.refusal.message.is_empty());
    let step = register(t.clone(), registration(&invite)).await.unwrap();
    let RegisterStep::SignedIn(nora) = step else {
        panic!("an invite signs in at once: {step:?}");
    };
    assert_eq!(nora.user.as_ref().unwrap().username, "nora");

    let issued = post(
        &t,
        "/api/v1/users/me/recovery-kit",
        &serde_json::json!({ "password": PASSWORD }),
        Some(&nora.token),
    )
    .await;
    let kit = issued["kit_secret"].as_str().unwrap().to_owned();
    let recover_with_kit = || {
        recover(
            t.clone(),
            "nora".into(),
            kit.clone().into(),
            NEW_PASSWORD.into(),
        )
    };
    let back = recover_with_kit().await.unwrap();
    assert_eq!(
        back.user.as_ref().unwrap().id,
        nora.user.as_ref().unwrap().id
    );
    // A recovery ends every session from before it.
    let id = back.user.as_ref().unwrap().id;
    let ended = check_kept_session(&*t, nora.token, id).await.unwrap();
    assert!(matches!(ended, KeptSession::Ended), "{ended:?}");
    let live = check_kept_session(&*t, back.token, id).await.unwrap();
    assert!(matches!(live, KeptSession::Live(_)), "{live:?}");
    let spent = recover_with_kit().await.unwrap_err();
    assert!(
        matches!(spent.error, TransportError::Http { status: 401, .. }),
        "{spent:?}"
    );
    let old = sign_in(t.clone(), "nora".into(), PASSWORD.into())
        .await
        .unwrap_err();
    assert!(
        matches!(old.error, TransportError::Http { status: 401, .. }),
        "{old:?}"
    );
    let step = sign_in(t, "nora".into(), NEW_PASSWORD.into())
        .await
        .unwrap();
    assert!(matches!(step, SignInStep::SignedIn(_)), "{step:?}");
}

/// Sign-in with TOTP: the password step asks for a code; a wrong code and
/// the code already used to confirm the enrolment are refused and keep the
/// challenge usable; a fresh code from the seeded secret signs in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn login_with_totp() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;

    let step = sign_in(t.clone(), "carol".into(), PASSWORD.into())
        .await
        .unwrap();
    let SignInStep::NeedsTotp(challenge) = step else {
        panic!("carol has TOTP: {step:?}");
    };
    let used = totp(&seeded.totp_secret, seeded.totp_used_step);
    let wrong = format!("{:06}", (used.parse::<u32>().unwrap() + 1) % 1_000_000);
    let (challenge, err) = challenge
        .verify(SecretString::from(wrong))
        .await
        .expect_err("a wrong code is refused");
    assert!(
        matches!(err.error, TransportError::Http { status: 401, .. }),
        "{err:?}"
    );
    let (challenge, err) = challenge
        .verify(SecretString::from(used))
        .await
        .expect_err("a used code is refused");
    assert!(matches!(err.error, TransportError::Http { .. }), "{err:?}");
    // The server accepts one step of skew either way; a step after the one
    // used at enrolment gives a code not used before.
    let fresh = totp(
        &seeded.totp_secret,
        totp_step().max(seeded.totp_used_step + 1),
    );
    let step = challenge
        .verify(SecretString::from(fresh))
        .await
        .map_err(|(_, e)| e)
        .unwrap();
    let SignInStep::SignedIn(signed) = step else {
        panic!("signed in after the code: {step:?}");
    };
    assert_eq!(signed.user.as_ref().unwrap().username, "carol");

    let mut carol = Device::new("carol");
    carol.connect(t, signed.token, seeded.general).await;
    carol.assert_protocol_clean();
    carol.shutdown().await;
}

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

/// Message search against the real server: words and a `from:` filter find
/// the sent messages (the reply shape decodes), and a filter-only search
/// pages newest first with the server's cursor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn message_search() {
    use owncord_client::types::{SearchRequest, SearchSort};

    let server = Server::start().await;
    let seeded = server.seed().await;
    let general = seeded.general;
    let ta = server.transport(server.port).await;
    let mut alice = Device::new("alice");
    alice
        .connect(ta.clone(), password_sign_in(&ta, "alice").await, general)
        .await;
    for i in 0..3 {
        let text = format!("searchable kiwifruit {i}");
        alice.send(general, &text).await;
        alice.wait_delivered(general, &text).await;
    }
    let req = |q: &str| SearchRequest {
        tz: Some("Europe/Brussels".to_owned()),
        ..SearchRequest::new(q)
    };
    let (h, sid) = (alice.h(), alice.sid());

    let page = h
        .search(sid, req("kiwifru from:alice"))
        .unwrap()
        .await
        .unwrap();
    assert_eq!(page.results.len(), 3);
    assert!(page.next_before.is_none(), "relevance with words: one page");
    assert!(
        page.results
            .iter()
            .all(|r| r.channel_id == general && r.user.username == "alice")
    );

    let mut filters = req("from:alice");
    filters.limit = 2;
    let first = h.search(sid, filters.clone()).unwrap().await.unwrap();
    assert_eq!(first.results.len(), 2);
    let cursor = first.next_before.expect("a filter-only search pages");
    let next = filters.next_page(cursor);
    assert_eq!(next.sort, SearchSort::Recent);
    let second = h.search(sid, next).unwrap().await.unwrap();
    assert!(!second.results.is_empty());
    assert!(second.results.iter().all(|r| r.message_id < cursor));

    alice.assert_protocol_clean();
    alice.shutdown().await;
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
    let account = serde_json::json!({
        "username": "alice", "password": PASSWORD, "invite_code": invite,
    });
    post(&t, "/api/v1/auth/register", &account, None).await;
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

    post(
        &t,
        "/api/v1/auth/logout",
        &serde_json::json!({}),
        Some(&token),
    )
    .await;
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

/// Every account call of Settings > Account against the real server, in the
/// order one user could make them: the reply shapes decode and the refusals
/// map to what the page shows. Ends with the account deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn account_security() {
    use owncord_client::{Account, AccountApi, AccountError, AccountHooks};

    struct NoHooks;
    impl AccountHooks for NoHooks {}

    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    let other_device = password_sign_in(&t, "alice").await;
    let token = password_sign_in(&t, "alice").await;
    let account = Account::new(t.clone(), token.clone(), std::sync::Arc::new(NoHooks));
    let new_password = "a-Different-passw0rd!";

    // Reads.
    assert!(!account.totp_enabled().await.unwrap());
    assert!(!account.recovery_kit().await.unwrap().enrolled);
    assert!(account.api_tokens().await.unwrap().is_empty());
    let devices = account.devices().await.unwrap();
    assert_eq!(devices.iter().filter(|d| d.is_current).count(), 1);
    assert!(devices.len() >= 2, "{devices:?}");

    // Password: a wrong one is refused; a change signs the others out.
    assert_eq!(
        account
            .change_password("not-the-password-1!".into(), new_password.into(), false)
            .await
            .unwrap_err(),
        AccountError::WrongPassword
    );
    let changed = account
        .change_password(PASSWORD.into(), new_password.into(), true)
        .await
        .unwrap();
    assert!(!changed.others_stay);
    assert!(
        t.get("/api/v1/auth/me", Some(&other_device), None)
            .await
            .is_err()
    );
    let devices = account.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert!(devices[0].is_current);

    // Recovery kit.
    let kit = account.new_recovery_kit(new_password.into()).await.unwrap();
    assert!(!kit.expose_secret().is_empty());
    assert!(account.recovery_kit().await.unwrap().enrolled);

    // Two-factor: set up, a wrong code, confirm, new codes, off.
    assert_eq!(
        account.start_totp(PASSWORD.into()).await.unwrap_err(),
        AccountError::WrongPassword
    );
    let setup = account.start_totp(new_password.into()).await.unwrap();
    assert!(!setup.backup_codes.is_empty());
    let secret = setup
        .uri
        .expose_secret()
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("secret="))
        .and_then(|s| {
            data_encoding::BASE32_NOPAD
                .decode(s.trim_end_matches('=').as_bytes())
                .ok()
        })
        .expect("a secret in the setup link");
    let code = totp(&secret, totp_step());
    let wrong = format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000);
    assert_eq!(
        account
            .confirm_totp(new_password.into(), wrong.into())
            .await
            .unwrap_err(),
        AccountError::WrongCode
    );
    account
        .confirm_totp(new_password.into(), code.into())
        .await
        .unwrap();
    assert!(account.totp_enabled().await.unwrap());
    let codes = account
        .new_recovery_codes(new_password.into())
        .await
        .unwrap();
    assert!(!codes.is_empty());
    account.disable_totp(new_password.into()).await.unwrap();
    assert!(!account.totp_enabled().await.unwrap());

    // Username: taken, then free.
    assert_eq!(
        account.change_username("bob".into()).await.unwrap_err(),
        AccountError::NameTaken
    );
    account.change_username("alicia".into()).await.unwrap();

    // One device out, then a row that is gone already.
    let step = sign_in(t.clone(), "alicia".into(), new_password.into())
        .await
        .unwrap();
    assert!(matches!(step, SignInStep::SignedIn(_)), "{step:?}");
    let devices = account.devices().await.unwrap();
    let other = devices.iter().find(|d| !d.is_current).unwrap().id;
    account.sign_out_device(other).await.unwrap();
    assert_eq!(account.devices().await.unwrap().len(), 1);
    assert_eq!(
        account.sign_out_device(other).await.unwrap_err(),
        AccountError::NotFound
    );
    assert_eq!(
        account.revoke_api_token(1).await.unwrap_err(),
        AccountError::NotFound
    );

    // Delete: a wrong password is refused; after it the sign-in is gone.
    assert_eq!(
        account.delete(PASSWORD.into()).await.unwrap_err(),
        AccountError::WrongPassword
    );
    account.delete(new_password.into()).await.unwrap();
    assert!(t.get("/api/v1/auth/me", Some(&token), None).await.is_err());

    // Signing out everywhere takes this device too.
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "bob").await;
    let bob = Account::new(t, token, std::sync::Arc::new(NoHooks));
    assert!(bob.sign_out_everywhere().await.unwrap());
}

/// The GIF calls against the real server: one without a provider key says
/// so, and saved GIFs are listed newest first until they are taken out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn gifs() {
    use owncord_client::gifs::{Gif, GifError, Gifs, GifsApi};

    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let gifs = Gifs::new(t.clone(), token);

    for (query, pos) in [("", None), ("a&b=c #é", Some("x=/1".to_owned()))] {
        assert_eq!(
            gifs.page(query.into(), pos).await.unwrap_err(),
            GifError::Disabled
        );
    }
    let gif = |name: &str| {
        let url = format!("https://static.klipy.com/a&b/{name}.gif?x=1");
        let preview = format!("https://static.klipy.com/{name}-small.gif");
        Gif::new(&url, &preview, name).unwrap()
    };
    let (cat, dog) = (gif("cat"), gif("dog"));
    assert!(gifs.favorites().await.unwrap().is_empty());
    for saved in [&cat, &dog, &cat] {
        gifs.save(saved.clone()).await.unwrap();
    }
    assert_eq!(gifs.favorites().await.unwrap(), [dog.clone(), cat.clone()]);
    gifs.unsave(std::sync::Arc::clone(&dog.url)).await.unwrap();
    gifs.unsave(dog.url).await.unwrap();
    assert_eq!(gifs.favorites().await.unwrap(), [cat]);
}

/// The calls of Settings > My uploads against the real server: the reply
/// shapes decode, every query is accepted, an uploaded file is listed and can
/// be removed, and a file that is not there reads as gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn my_uploads() {
    use owncord_client::my_uploads::{
        MyUploads, UploadQuery, UploadSort, UploadsApi, UploadsError,
    };

    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let files = MyUploads::new(t.clone(), token);

    assert_eq!(files.usage().await.unwrap().used_bytes, 0);
    for sort in [UploadSort::Newest, UploadSort::Largest] {
        for name in ["", "a&b=c #é"] {
            let query = UploadQuery {
                sort,
                name: name.into(),
                cursor: None,
            };
            let page = files.list(query).await.unwrap();
            assert!(page.items.is_empty());
            assert_eq!(page.next_cursor, None);
        }
    }
    let bytes = silent_wav();
    let mut alice = RawClient::connect(&t, "alice").await;
    let id = alice.upload("tone.wav", "audio/wav", &bytes).await;
    let general = seeded.general.get();
    alice
        .say(general, "listen", json!({"attachments": [id.clone()]}))
        .await;
    let size = u64::try_from(bytes.len()).unwrap();
    assert_eq!(files.usage().await.unwrap().used_bytes, size);
    let query = UploadQuery {
        sort: UploadSort::Largest,
        name: "TONE".into(),
        cursor: None,
    };
    let page = files.list(query.clone()).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!(&*row.attachment.filename, "tone.wav");
    assert_eq!(row.channel_id, Some(seeded.general));
    assert!(row.removable);
    files.remove(id).await.unwrap();
    assert!(files.list(query).await.unwrap().items.is_empty());
    assert_eq!(files.usage().await.unwrap().used_bytes, 0);

    assert_eq!(
        files
            .remove("00000000-0000-4000-8000-000000000000".into())
            .await
            .unwrap_err(),
        UploadsError::Gone
    );
}

/// The media window (UI-98): a channel's files by kind, name, sender, order
/// and month, a page at a time, against the server's answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn channel_media() {
    use owncord_client::channel_media::{
        ChannelMedia, ChannelMediaPage, MediaError, MediaKind, MediaOrder, MediaQuery,
    };

    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let media = ChannelMedia::new(t.clone(), token.clone());
    let general = seeded.general;

    let query = MediaQuery::default();
    let page = media.page(general, &query).await.unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next_cursor, "");

    let mut alice = RawClient::connect(&t, "alice").await;
    let png = owncord_client::images::encode_png(2, 2, &[90; 16]).unwrap();
    let mut pictures = Vec::new();
    for n in 0..3 {
        let name = format!("cat & dog {n}.png");
        let id = alice.upload(&name, "image/png", &png).await;
        alice
            .say(general.get(), "look", json!({"attachments": [id.clone()]}))
            .await;
        pictures.push(id);
    }
    let tone = alice.upload("tone.wav", "audio/wav", &silent_wav()).await;
    alice
        .say(general.get(), "listen", json!({"attachments": [tone]}))
        .await;

    let ids = |page: &ChannelMediaPage| -> Vec<String> {
        (page.items.iter())
            .map(|i| i.attachment.id.to_string())
            .collect()
    };
    let first = media.page(general, &query).await.unwrap();
    pictures.reverse();
    assert_eq!(ids(&first), pictures, "newest first, and no sound");
    // A cursor of the server, from a shorter page than the client asks for.
    let path = format!("/api/v1/channels/{general}/media?kind=media&order=newest&limit=1");
    let short = t.get(&path, Some(&token), None).await.unwrap();
    let short: serde_json::Value = serde_json::from_slice(&short).unwrap();
    let next = MediaQuery {
        cursor: Some(short["next_cursor"].as_str().unwrap().into()),
        ..query.clone()
    };
    let rest = media.page(general, &next).await.unwrap();
    assert_eq!(ids(&rest), pictures[1..]);
    assert_eq!(rest.next_cursor, "");

    let me = first.items[0].user.id;
    let one = MediaQuery {
        name: "& DOG 2.".into(),
        from: Some(me),
        order: MediaOrder::Oldest,
        tz: "Europe/Brussels".into(),
        ..MediaQuery::default()
    };
    assert_eq!(media.page(general, &one).await.unwrap().items.len(), 1);
    let files = MediaQuery {
        kind: MediaKind::Files,
        ..MediaQuery::default()
    };
    let sounds = media.page(general, &files).await.unwrap();
    assert_eq!(sounds.items.len(), 1);
    assert_eq!(&*sounds.items[0].attachment.filename, "tone.wav");

    let months = media.months(general, &query).await.unwrap().months;
    let count: u64 = months.iter().map(|m| m.count).sum();
    assert_eq!(count, 3);
    let jump = MediaQuery {
        month: Some(months[0].month.clone()),
        ..query.clone()
    };
    assert!(!media.page(general, &jump).await.unwrap().items.is_empty());
    assert!(media.usage().await.unwrap().used_bytes > 0);

    let nowhere = owncord_client::types::ChannelId::new(999_999).unwrap();
    assert_eq!(media.page(nowhere, &query).await.unwrap_err(), MediaError);
}

/// A WAV file of eight silent samples.
fn silent_wav() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend(44_u32.to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16_u32.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(8_000_u32.to_le_bytes());
    b.extend(8_000_u32.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(8_u16.to_le_bytes());
    b.extend(b"data");
    b.extend(8_u32.to_le_bytes());
    b.extend([128_u8; 8]);
    b
}

/// The account of someone who has used the server: threads they follow, a
/// group DM everyone else left, files, reactions, pins, a labelled channel
/// they did not accept. Records the shape of every frame and reply on the
/// way and checks it against the recording the fake server is held to; then
/// the client signs in as that account and must read all of it.
///
/// `OWNCORD_RECORD_SHAPES=1` writes the recording instead of checking it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_used_account_and_the_recorded_shapes() {
    let server = Server::start_with_voice().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let general = seeded.general.get();
    let voice = seeded.voice.get();

    let mut owner = RawClient::connect(&t, "owner").await;
    let mut alice = RawClient::connect(&t, "alice").await;
    let mut bob = RawClient::connect(&t, "bob").await;
    let me = |v: &serde_json::Value| v["id"].as_i64().unwrap();
    let alice_id = me(&alice.get("GET auth/me", "/api/v1/auth/me").await);
    let bob_id = me(&bob.get("GET auth/me", "/api/v1/auth/me").await);
    let owner_id = me(&owner.get("GET auth/me", "/api/v1/auth/me").await);

    // Nobody has the channel open: activity hints instead of messages.
    owner.say(general, "before anyone looks", json!({})).await;
    alice.wait("channel_activity").await;
    for c in [&mut owner, &mut alice, &mut bob] {
        c.send("channel_focus", json!({"channel_id": general}))
            .await;
        c.send("ping", json!({})).await;
        c.wait("pong").await;
    }

    // Messages, with a file, a reply and a mention.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let cmid = format!("{now}:00000000-0000-4000-8000-000000000001");
    let first = alice
        .say(general, "hello @bob", json!({"client_message_id": cmid}))
        .await;
    bob.wait("chat_message").await;
    alice
        .say(general, "hello @bob", json!({"client_message_id": cmid}))
        .await;
    let file = alice.upload("tone.wav", "audio/wav", &silent_wav()).await;
    let with_file = alice
        .say(general, "listen", json!({"attachments": [file]}))
        .await;
    let reply = bob
        .say(
            general,
            "nice",
            json!({"reply_to": with_file, "reply_ping": true}),
        )
        .await;
    alice.wait("chat_message").await;
    let gone = bob.say(general, "wrong channel", json!({})).await;
    alice
        .say(general, "which one?", json!({"reply_to": gone}))
        .await;
    alice
        .send(
            "chat_edit",
            json!({"message_id": first, "content": "hello @bob!"}),
        )
        .await;
    bob.wait("chat_edited").await;
    bob.send("chat_delete", json!({"message_id": gone})).await;
    alice.wait("chat_deleted").await;
    for kind in ["reaction_add", "reaction_remove", "reaction_add"] {
        bob.send(kind, json!({"message_id": first, "emoji": "👍"}))
            .await;
        alice.wait("reaction_update").await;
    }
    let pin = format!("/api/v1/channels/{general}/pins/{first}");
    owner.write("POST pins", "POST", &pin, json!({})).await;
    alice.wait("chat_pinned").await;
    alice
        .send("chat_edit", json!({"message_id": 999_999, "content": "x"}))
        .await;
    alice.wait("error").await;

    // Threads: one empty, one with posts, one deleted.
    let mut threads = Vec::new();
    for (on, name) in [(first, "Greetings"), (with_file, "Tone"), (reply, "Nice")] {
        let p = json!({"channel_id": general, "message_id": on, "name": name});
        alice.send("thread_create", p).await;
        let ok = alice.wait("thread_create_ok").await;
        threads.push(ok["thread"]["id"].as_i64().unwrap());
        alice.wait("thread_changed").await;
    }
    let p = json!({"channel_id": general, "message_id": first, "name": "Mine"});
    bob.send("thread_create", p).await;
    bob.wait("error").await;
    bob.say(threads[1], "in the thread, @alice", json!({}))
        .await;
    alice.wait("thread_follow_update").await;
    alice
        .send(
            "thread_update",
            json!({"thread_id": threads[1], "name": "Tones"}),
        )
        .await;
    alice.wait("thread_update_ok").await;
    // The post itself is announced a moment later, or with the rename.
    while alice.wait("thread_changed").await["thread"]["last_message_at"].is_null() {}
    for follow in [true, false] {
        owner
            .send(
                "thread_follow",
                json!({"thread_id": threads[1], "follow": follow}),
            )
            .await;
        owner.wait("thread_follow_ok").await;
        owner.wait("thread_follow_update").await;
    }
    owner
        .send("thread_delete", json!({"thread_id": threads[2]}))
        .await;
    alice.wait("thread_deleted").await;

    // DMs: a request that is accepted, a 1:1 with a message, a group its
    // other members leave, one that stays, one nobody wrote in.
    let dm = bob
        .write(
            "POST dms",
            "POST",
            "/api/v1/dms",
            json!({"recipient_id": alice_id}),
        )
        .await;
    bob.say(dm["channel_id"].as_i64().unwrap(), "hi", json!({}))
        .await;
    let request = me(&alice.wait("dm_request").await);
    alice.get("GET dm-requests", "/api/v1/dm-requests").await;
    let accept = format!("/api/v1/dm-requests/{request}/accept");
    alice
        .write("POST dm-requests", "POST", &accept, json!({}))
        .await;
    alice.wait("dm_channel_open").await;
    let stranger = owner
        .write(
            "POST dms",
            "POST",
            "/api/v1/dms",
            json!({"recipient_id": bob_id}),
        )
        .await["channel_id"]
        .as_i64()
        .unwrap();
    owner.say(stranger, "hi, a question", json!({})).await;
    let group = json!({"recipient_ids": [bob_id, owner_id], "name": ""});
    let mut groups = Vec::new();
    for _ in 0..3 {
        let g = alice
            .write("POST dms/group", "POST", "/api/v1/dms/group", group.clone())
            .await;
        groups.push(g["channel_id"].as_i64().unwrap());
        bob.wait("dm_channel_open").await;
        owner.wait("dm_channel_open").await;
    }
    alice.say(groups[1], "all here", json!({})).await;
    let kept = format!("/api/v1/dms/{}", groups[1]);
    alice
        .write("PATCH dms", "PATCH", &kept, json!({"name": "Us"}))
        .await;
    bob.wait("dm_channel_open").await;
    let bobs_seat = format!("{kept}/members/{bob_id}");
    alice
        .write("DELETE dms", "DELETE", &bobs_seat, json!({}))
        .await;
    bob.wait("dm_channel_close").await;
    let left = format!("/api/v1/dms/{}", groups[0]);
    bob.write("DELETE dms", "DELETE", &left, json!({})).await;
    owner.write("DELETE dms", "DELETE", &left, json!({})).await;
    let rename = json!({"name": "Just me"});
    alice.write("PATCH dms", "PATCH", &left, rename).await;

    // A labelled channel alice did not accept.
    let made = json!({"name": "after-dark", "type": "text"});
    let made = owner
        .write("POST admin channels", "POST", "/admin/api/channels", made)
        .await;
    let dark = made["id"].as_i64().unwrap();
    alice.wait("channel_create").await;
    let path = format!("/admin/api/channels/{dark}");
    owner
        .write(
            "PATCH admin channels",
            "PATCH",
            &path,
            json!({"nsfw": true}),
        )
        .await;
    alice.wait("channel_update").await;
    let ack = format!("/api/v1/channels/{dark}/nsfw-acknowledgement");
    owner.write("PUT nsfw", "PUT", &ack, json!({})).await;
    owner.say(dark, "for those who accepted", json!({})).await;
    loop {
        let hint = alice.wait("channel_activity").await;
        let rows = hint["channels"].as_array().unwrap();
        if let Some(r) = rows.iter().find(|r| r["channel_id"] == dark) {
            assert!(r.get("author_id").is_none(), "{r}");
            break;
        }
    }

    // One call per account: the second device takes it from the first.
    let mut second = RawClient::connect(&t, "alice").await;
    for c in [&mut alice, &mut second] {
        c.send("voice_join", json!({"channel_id": voice})).await;
        c.wait("voice_token").await;
        c.wait("voice_state").await;
    }
    alice.wait("voice_disconnected").await;
    let mut late = RawClient::connect(&t, "bob").await;
    late.send("ping", json!({})).await;
    late.wait("pong").await;
    second.send("voice_leave", json!({})).await;
    bob.wait("voice_leave").await;

    // The reads.
    let messages = format!("/api/v1/channels/{general}/messages?limit=50");
    alice.get("GET messages", &messages).await;
    let around = format!("/api/v1/channels/{general}/messages/around/{first}?limit=50");
    alice.get("GET messages around", &around).await;
    let pins = format!("/api/v1/channels/{general}/pins");
    alice.get("GET pins", &pins).await;
    for group in &groups[..2] {
        let messages = format!("/api/v1/channels/{group}/messages");
        alice.get("GET messages", &messages).await;
    }
    let users = format!("/api/v1/channels/{general}/messages/{first}/reactions/%F0%9F%91%8D/users");
    alice.get("GET reaction users", &users).await;
    let list = format!("/api/v1/channels/{general}/threads");
    alice.get("GET threads", &list).await;
    for id in &threads[..2] {
        alice
            .get("GET thread", &format!("/api/v1/threads/{id}"))
            .await;
    }
    alice.get("GET search", "/api/v1/search?q=hello").await;
    alice.get("GET dms", "/api/v1/dms").await;
    bob.get("GET dm-requests", "/api/v1/dm-requests").await;

    // The same device again: a resume, then the full state of a used
    // account.
    let resumed = alice.again(alice.last_seq().saturating_sub(3)).await;
    alice.wait("error").await;
    let full = resumed.again(0).await;

    // The client itself, signing in to that account.
    let mut device = Device::new("alice");
    let token = password_sign_in(&t, "alice").await;
    device.connect(t.clone(), token, seeded.general).await;
    device.wait_delivered(seeded.general, "listen").await;
    device.assert_protocol_clean();
    let row = device.with_content(seeded.general, "listen").remove(0);
    let now = jiff::Timestamp::now();
    let at: jiff::Timestamp = row.timestamp.parse().expect("a message has a time");
    assert!(now.duration_since(at).as_secs() < 120, "{at}");
    let mime = row.attachments[0].mime_type.as_deref();
    assert!(mime.is_some_and(|m| m.starts_with("audio/")), "{mime:?}");
    let view = &device.view;
    let followed: Vec<_> = view.threads.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(followed.len(), 2, "{followed:?}");
    let alone = view.dms.iter().find(|d| d.id.get() == groups[0]);
    assert!(alone.is_some_and(|d| d.peers.is_empty()), "{alone:?}");
    device.shutdown().await;
    let rarer = frames::rarer_frames(&t, general, voice).await;

    let mut shapes = Shapes::default();
    for c in [&owner, &alice, &bob, &second, &late, &resumed, &full]
        .into_iter()
        .chain(&rarer)
    {
        c.record(&mut shapes);
    }
    if std::env::var_os("OWNCORD_RECORD_SHAPES").is_some() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../owncord-testserver/fixtures/server-shapes.json"
        );
        std::fs::write(file, shapes.to_json()).unwrap();
    } else {
        // A key this build does not know yet is an addition, which the
        // protocol allows; anything else changes what the fake must send.
        let differences = shapes.differences(&Shapes::recorded());
        let (added, changed): (Vec<_>, Vec<_>) = differences
            .into_iter()
            .partition(|d| d.ends_with("unknown key") || d.ends_with("not recorded"));
        eprintln!("not in the recording: {added:#?}");
        assert_eq!(
            changed,
            Vec::<String>::new(),
            "the recording is out of date"
        );
    }
}
