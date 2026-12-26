//! Joining: the key first, then the room; what refuses a join.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// Room 1 was closed before room 2 was joined; gives the log.
fn closed_before_the_next(h: &Harness) -> Vec<Log> {
    let log = h.script.log();
    let closed = log
        .iter()
        .position(|l| *l == Log::Close { room: 1 })
        .unwrap();
    let joined = log
        .iter()
        .position(|l| matches!(l, Log::Join { room: 2, .. }))
        .unwrap();
    assert!(closed < joined, "{log:?}");
    log
}

#[tokio::test(start_paused = true)]
async fn a_holder_joins_with_its_key_once_secured() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "announce", "connected:true"]
    );
    let log = h.script.log();
    let Log::Join {
        room,
        url,
        token,
        keys,
        send,
        rejoin,
    } = &log[0]
    else {
        panic!("{log:?}");
    };
    assert_eq!(url, "wss://chat.example.org/livekit");
    assert_eq!(token, "token-1");
    assert_eq!(*send, KeySlot::Zero);
    assert!(!rejoin);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].0, KeySlot::Zero);
    // The key is put in again once joined, then the send slot.
    assert_eq!(
        log[1..],
        [
            Log::SetKey {
                room: *room,
                slot: KeySlot::Zero,
                key: keys[0].1.clone(),
            },
            Log::SendWith {
                room: *room,
                slot: KeySlot::Zero,
            },
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_member_without_a_key_never_joins_and_fails_closed() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Member);
    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: vec![participant(1), participant(ME)],
        },
    ));
    let mut seen = Vec::new();
    loop {
        let (text, _) = h.next(a).await;
        let end = text.starts_with("disconnected");
        seen.push(text);
        if end {
            break;
        }
    }
    assert_eq!(
        seen,
        [
            "connecting",
            "announce",
            "announce",
            "WaitsFor(Some(UserId(1)))",
            "announce",
            "announce",
            "announce",
            "announce",
            "announce",
            "announce",
            "error:E2ee(NoRoomKey)",
            "disconnected:ConnectionLost"
        ]
    );
    assert!(h.script.log().is_empty(), "no room before a key");
}

#[tokio::test(start_paused = true)]
async fn a_member_joins_with_the_offered_key_and_switches_staged_slots() {
    let mut h = Harness::new();
    let a = owner(1);
    let mut holder = Holder::new();
    h.start(a, KeyRole::Member);
    assert_eq!(h.next(a).await.0, "connecting");
    let (_, own) = h.next(a).await;
    let mine = announce_of(ME, &own);

    holder.handle(Input::Roster(vec![uid(1), uid(ME)]));
    holder.handle(Input::Announce(mine));
    let offers = holder.take_offers();
    assert_eq!(offers.len(), 1);

    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: vec![participant(1), participant(ME)],
        },
    ));
    h.submit(signal(a, VoiceInboundEvent::Announce(holder.announce())));
    for o in offers {
        h.submit(signal(a, VoiceInboundEvent::Offer(o)));
    }
    assert_eq!(h.outputs(a).await, ["peer:1:FirstSight", "connected:true"]);
    let Log::Join { room, keys, .. } = &h.script.log()[0] else {
        panic!()
    };
    let room = *room;
    assert_eq!(keys.iter().map(|k| &k.1).collect::<Vec<_>>(), [&holder.key]);

    // Rotation: the next key is staged in the other slot, received with
    // at once and sent with only after the switch delay.
    let first_slot = keys[0].0;
    tokio::time::advance(ROTATION_INTERVAL).await;
    holder.handle(Input::Tick);
    for o in holder.take_offers() {
        h.submit(signal(a, VoiceInboundEvent::Offer(o)));
    }
    h.settle().await;
    let staged = Log::SetKey {
        room,
        slot: first_slot.other(),
        key: holder.key.clone(),
    };
    let log = h.script.log();
    let at = log.iter().position(|l| *l == staged).expect("staged key");
    assert!(!log[at..].iter().any(|l| matches!(l, Log::SendWith { .. })));
    tokio::time::advance(KEY_SWITCH_DELAY).await;
    h.settle().await;
    assert_eq!(
        h.script.log().last(),
        Some(&Log::SendWith {
            room,
            slot: first_slot.other(),
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_new_join_waits_until_the_old_room_is_closed() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), owner(2));
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let slow_close = h.script.hold_close();
    h.start(b, KeyRole::Holder);
    assert_eq!(h.outputs(a).await.last().unwrap(), "error:Superseded");
    assert_eq!(
        h.script.joins(),
        [1],
        "no second room while the first closes"
    );
    slow_close.send(()).unwrap();
    h.settle().await;
    closed_before_the_next(&h);
    assert_eq!(
        h.outputs(b).await,
        ["connecting", "announce", "connected:true"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_join_that_finishes_after_its_call_ended_is_closed_first() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), owner(2));
    let first = h.script.stubborn();
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.start(b, KeyRole::Holder);
    h.settle().await;
    assert_eq!(h.script.joins(), [1]);
    first.send(true).unwrap();
    h.settle().await;
    let log = closed_before_the_next(&h);
    assert!(
        !log.iter().any(|l| matches!(l, Log::SetKey { room: 1, .. })),
        "the stale room gets no key: {log:?}"
    );
    assert!(!h.outputs(a).await.contains(&"connected:true".to_owned()));
    assert_eq!(h.outputs(b).await.last().unwrap(), "connected:true");
}

#[tokio::test(start_paused = true)]
async fn disconnect_closes_the_room_and_later_directives_are_ignored() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.submit(VoiceDirective::Disconnect {
        owner: a,
        reason: DisconnectReason::UserLeft,
    });
    h.submit(VoiceDirective::Resumed { owner: a });
    h.submit(VoiceDirective::Resumed { owner: owner(9) });
    assert_eq!(
        h.outputs(a).await,
        [
            "connecting",
            "announce",
            "connected:true",
            "disconnected:UserLeft"
        ]
    );
    assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
}

#[tokio::test(start_paused = true)]
async fn resumed_announces_again() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    h.submit(VoiceDirective::Resumed { owner: owner(9) });
    assert!(h.outputs(a).await.is_empty());
    h.submit(VoiceDirective::Resumed { owner: a });
    assert_eq!(h.outputs(a).await, ["announce"]);
}

#[tokio::test(start_paused = true)]
async fn joins_are_refused_without_the_pinned_signalling_clients() {
    let mut h = Harness::new();
    h.script.not_ready.store(true, Ordering::SeqCst);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "error:Connect", "disconnected:ConnectionLost"]
    );
    assert!(h.script.log().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_url_off_the_server_host_is_refused() {
    let mut h = Harness::new();
    let a = owner(1);
    let VoiceDirective::Connect {
        owner,
        token,
        initial_role,
        devices,
        security,
        rejoin,
        ..
    } = connect(a, KeyRole::Holder)
    else {
        unreachable!()
    };
    h.submit(VoiceDirective::Connect {
        owner,
        url: Arc::from("wss://elsewhere.example/livekit"),
        token,
        initial_role,
        devices,
        security,
        rejoin,
    });
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "error:Connect", "disconnected:ConnectionLost"]
    );
    assert!(h.script.log().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_key_the_room_refuses_ends_the_call() {
    let mut h = Harness::new();
    h.script.refuse_keys.store(true, Ordering::SeqCst);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        [
            "connecting",
            "announce",
            "error:E2ee(NoRoomKey)",
            "disconnected:ConnectionLost"
        ]
    );
    assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
}
