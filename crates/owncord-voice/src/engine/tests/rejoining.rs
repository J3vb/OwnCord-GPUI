//! A lost room: joined again with a bound, or given up.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

#[tokio::test(start_paused = true)]
async fn a_lost_room_is_joined_again_with_the_latest_token() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    h.submit(VoiceDirective::RefreshToken {
        owner: a,
        token: VoiceToken(SecretString::from("fresh")),
    });
    h.settle().await;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(
        h.outputs(a).await,
        ["reconnecting", "connected:true", "reconnecting"]
    );
    tokio::time::advance(rejoin_delay(1)).await;
    assert_eq!(h.outputs(a).await, ["connected:true"]);
    let log = h.script.log();
    assert!(log.contains(&Log::Close { room: 1 }));
    let Some(Log::Join { token, keys, .. }) =
        log.iter().find(|l| matches!(l, Log::Join { room: 2, .. }))
    else {
        panic!("{log:?}")
    };
    assert_eq!(token, "fresh");
    assert_eq!(keys.len(), 1);
}

/// Runs until the call `owner` ends; what it told, and how long it took.
async fn until_ended(h: &mut Harness, owner: VoiceOwner) -> (Vec<String>, Duration) {
    let start = tokio::time::Instant::now();
    let mut seen = Vec::new();
    loop {
        let (text, _) = h.next(owner).await;
        let end = text.starts_with("disconnected");
        seen.push(text);
        if end {
            return (seen, start.elapsed());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_that_never_had_a_room_ends_after_its_tries() {
    let mut h = Harness::new();
    let a = owner(1);
    for _ in 0..=MAX_JOIN_TRIES {
        h.script.plan(Plan::Fail);
    }
    h.start(a, KeyRole::Holder);
    let (seen, took) = until_ended(&mut h, a).await;
    assert_eq!(
        seen,
        [
            "connecting",
            "announce",
            "error:Connect",
            "disconnected:ConnectionLost"
        ]
    );
    assert_eq!(took, Duration::from_secs(1 + 2 + 4));
    assert_eq!(h.script.joins().len(), MAX_JOIN_TRIES as usize);
}

/// A call that was lost with the connection had a room before: after a
/// restart the media server may need as long as the server to come up.
#[tokio::test(start_paused = true)]
async fn a_call_joined_again_has_as_long_as_a_lost_room() {
    let mut h = Harness::new();
    let a = owner(1);
    for _ in 0..=MAX_JOIN_TRIES {
        h.script.plan(Plan::Fail);
    }
    let mut again = connect(a, KeyRole::Holder);
    if let VoiceDirective::Connect { rejoin, .. } = &mut again {
        *rejoin = true;
    }
    h.submit(again);
    let mut seen = Vec::new();
    while seen.last().is_none_or(|s| s != "connected:true") {
        seen.push(h.next(a).await.0);
    }
    let failed = seen.iter().filter(|s| *s == "reconnecting").count();
    assert_eq!(failed, 1 + MAX_JOIN_TRIES as usize);
    assert!(!seen.contains(&"error:Connect".to_owned()), "{seen:?}");
}

/// The tries are over, so nothing keeps the channel: it can be joined.
#[tokio::test(start_paused = true)]
async fn a_channel_can_be_joined_again_after_its_tries() {
    let mut h = Harness::new();
    let (a, b) = (owner(1), owner(2));
    for _ in 0..MAX_JOIN_TRIES {
        h.script.plan(Plan::Fail);
    }
    h.start(a, KeyRole::Holder);
    until_ended(&mut h, a).await;
    h.start(b, KeyRole::Holder);
    assert_eq!(
        h.outputs(b).await,
        ["connecting", "announce", "connected:true"]
    );
}

/// Whoever ended the room, it is joined again: quickly at first, then
/// every 15 s, for five minutes.
/// Edge case: a rejoin that fails is one request as well.
#[tokio::test(start_paused = true)]
async fn a_rejoin_is_one_request_and_waits_its_own_little_longer() {
    let h = Harness::new();
    let a = owner(1);
    let more = Duration::from_millis(700);
    *h.script.spread.lock().unwrap() = more;
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.script.plan(Plan::Fail);
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    for n in 1..=2 {
        tokio::time::advance(rejoin_delay(n)).await;
        h.settle().await;
        assert_eq!(h.script.joins().len() as u32, n, "not all at once");
        tokio::time::advance(more).await;
        h.settle().await;
        assert_eq!(h.script.joins().len() as u32, n + 1);
    }
    let rejoins: Vec<_> = (h.script.log().into_iter())
        .filter_map(|l| match l {
            Log::Join { rejoin, .. } => Some(rejoin),
            _ => None,
        })
        .collect();
    assert_eq!(rejoins, [false, true, true]);
}

#[tokio::test(start_paused = true)]
async fn a_lost_room_is_joined_again_for_five_minutes() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    for _ in 0..100 {
        h.script.plan(Plan::Fail);
    }
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    let mut joins = Vec::new();
    for second in 1..=60 {
        tokio::time::advance(Duration::from_secs(1)).await;
        h.settle().await;
        if h.script.joins().len() - 1 > joins.len() {
            joins.push(second);
        }
    }
    assert_eq!(joins, [3, 9, 15, 21, 27, 42, 57]);
    let (seen, took) = until_ended(&mut h, a).await;
    let took = took + Duration::from_secs(60);
    assert!(took <= REJOIN_FOR && took + rejoin_delay(9) > REJOIN_FOR);
    assert!(seen.iter().filter(|s| *s == "reconnecting").count() > 15);
    assert_eq!(
        seen[seen.len() - 2..],
        ["error:Connect", "disconnected:ConnectionLost"]
    );
}

/// The SDK's own restoring of a connection has a bound; one it restores
/// in time keeps its room.
#[tokio::test(start_paused = true)]
async fn a_connection_the_sdk_does_not_restore_is_replaced() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    tokio::time::advance(RESTORE_WAIT - Duration::from_secs(1)).await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.settle().await;
    tokio::time::advance(RESTORE_WAIT * 2).await;
    h.settle().await;
    assert_eq!(h.script.joins(), [1]);

    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    // Told again on the way: the time runs from the first.
    tokio::time::advance(RESTORE_WAIT / 2).await;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    tokio::time::advance(RESTORE_WAIT / 2).await;
    h.settle().await;
    assert!(h.script.log().contains(&Log::Close { room: 1 }));
    tokio::time::advance(rejoin_delay(1)).await;
    h.settle().await;
    assert_eq!(h.script.joins(), [1, 2]);
    let seen = h.outputs(a).await;
    assert_eq!(seen.last().map(String::as_str), Some("connected:true"));
}

/// Loses room after room, each `up` after it was joined, until the call
/// ends or `rooms` were joined. Whether it ended, and after how long.
async fn lose_rooms(up: Duration, rooms: u64) -> (bool, Duration) {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    let start = tokio::time::Instant::now();
    for room in 1..=rooms {
        tokio::time::advance(up).await;
        h.script.signal(room, RoomSignal::Lost).await;
        for _ in 0..16 {
            h.settle().await;
            if h.script.joins().len() as u64 > room {
                break;
            }
            tokio::time::advance(Duration::from_secs(1)).await;
        }
        let seen = h.outputs(a).await;
        if seen.iter().any(|o| o.starts_with("disconnected")) {
            return (true, start.elapsed());
        }
    }
    (false, start.elapsed())
}

#[tokio::test(start_paused = true)]
async fn rooms_that_drop_right_after_joining_do_not_extend_the_rejoins() {
    let (ended, took) = lose_rooms(Duration::ZERO, 100).await;
    assert!(ended);
    assert!(took <= REJOIN_FOR + Duration::from_secs(16), "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn a_room_that_stayed_up_starts_a_fresh_rejoin_budget() {
    let (ended, took) = lose_rooms(STABLE_AFTER, 20).await;
    assert!(!ended);
    assert!(took > REJOIN_FOR * 2);
    assert!(
        took <= (STABLE_AFTER + rejoin_delay(1)) * 20,
        "each loss at the first delay: {took:?}"
    );
}
