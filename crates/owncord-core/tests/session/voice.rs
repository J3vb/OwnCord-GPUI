//! The voice queue: tokens, rosters, peer keys and call signals.

use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{ConnectionState, SessionCommand, VoiceFrame, VoiceSignal};
use owncord_proto::payloads::{VoiceSpeak, VoiceWatching};
use serde_json::{Value, json};

use crate::SessionHarness;
use crate::common::{Harness, ME, TOKEN, ch, server};

/// The server replays the voice changes of a room the user cannot read last,
/// under their old `seq`: they still count, in their own order.
#[tokio::test(start_paused = true)]
async fn voice_changes_replayed_last_reach_the_roster() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let row = |user: i64| {
        serde_json::from_str::<Value>(&voice_state(user, 10)).unwrap()["payload"].clone()
    };
    h.server.broadcast("voice_state", row(2));
    let voices = |h: &mut Harness| -> Vec<i64> {
        h.pump();
        h.view.voice.iter().map(|r| r.user_id.get()).collect()
    };
    h.until("the first voice", Duration::from_secs(5), |h| {
        voices(h) == [2]
    })
    .await;
    h.server.script(|s| s.voice_replayed_last = true);
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.server
        .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 2}));
    h.server.broadcast("voice_state", row(3));
    let missed = h.server.post(1, 3, "missed");
    h.window(1, &[missed]).await;
    h.until("the roster", Duration::from_secs(5), |h| voices(h) == [3])
        .await;
    assert_eq!(h.auths().len(), 2);
    assert_eq!(h.auths()[1]["payload"]["last_seq"], 1, "a resume");
    // An older change of the same user than the one applied is no news.
    let mut old: Value = json!({"type": "voice_leave", "seq": 2});
    old["payload"] = json!({"channel_id": 10, "user_id": 3});
    h.server.inject(&old.to_string());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(voices(&mut h), [3]);
    h.finish().await;
}

/// The voice queue is full when the `voice_token` arrives: the token waits
/// for room (behind a roster resync) instead of being dropped.
#[tokio::test(start_paused = true)]
async fn a_voice_token_waits_for_room_in_a_full_voice_queue() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while the join is answered.
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(10),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    h.until("joined", Duration::from_secs(5), |h| {
        h.server.call_of_token(TOKEN) == Some(10)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut got = Vec::new();
    while got.len() < 4 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        let token = matches!(sig, VoiceSignal::Token { .. });
        got.push(format!("{sig:?}"));
        if token {
            break;
        }
    }
    assert!(
        got.last().is_some_and(|s| s.starts_with("Token")),
        "the token arrived: {got:?}"
    );
    assert!(h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 1);
    h.finish().await;
}

/// A member's own ring reaches the voice side; while the queue is full it
/// is dropped, and nothing is rebuilt for it.
#[tokio::test(start_paused = true)]
async fn a_peers_ring_is_passed_on_or_dropped_never_rebuilt() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    let ring = |h: &Harness, speaking: serde_json::Value| {
        h.server.inject(
            &json!({"type": "voice_speaking", "payload": {"user_id": 5, "speaking": speaking}})
                .to_string(),
        );
    };
    let dropped = |h: &Harness| h.handle.counters().voice_dropped.load(Ordering::SeqCst);
    // `ready` filled the queue.
    for _ in 0..20 {
        ring(&h, json!(true));
    }
    h.until("dropped", Duration::from_secs(5), |h| dropped(h) >= 20)
        .await;
    while let Ok(sig) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await {
        assert!(
            matches!(
                sig,
                Some(VoiceSignal::Ready { .. } | VoiceSignal::Resumed { .. })
            ),
            "{sig:?}"
        );
    }
    ring(&h, json!(null));
    let next = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
        .await
        .expect("a voice signal")
        .unwrap();
    assert!(
        matches!(next, VoiceSignal::Speaking { user, speaking: None } if user.get() == 5),
        "no resync before it: {next:?}"
    );
    h.finish().await;
}

/// More call signals arrive than the session can park while the voice queue
/// is full: the resync that follows says signals were lost, so the call
/// state is reconciled against the roster.
#[tokio::test(start_paused = true)]
async fn a_resync_after_dropped_call_signals_says_so() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while the moves arrive.
    for to in 0..20 {
        h.server.inject(
            &json!({"type": "voice_moved", "payload": {"to_channel_id": 100 + to}}).to_string(),
        );
    }
    h.until("moves applied", Duration::from_secs(5), |h| {
        h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 4
    })
    .await;
    let mut resync = None;
    for _ in 0..40 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync { lost, .. } = sig {
            resync = Some(lost);
            break;
        }
    }
    assert_eq!(resync, Some(true));
    h.finish().await;
}

/// A `voice_leave` queued to a writer that never writes it is not `Sent`:
/// it stays owed.
#[tokio::test(start_paused = true)]
async fn a_leave_the_writer_never_wrote_stays_owed() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.conn().stall_writes(true);
    let (reply, outcome) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    let session = h.session.take().unwrap();
    let exit = session.finish(Duration::from_millis(500)).await;
    assert!(exit.leave_owed, "the leave is still owed");
    assert!(
        !matches!(outcome.await, Ok(owncord_core::LeaveOutcome::Sent)),
        "never reported as sent"
    );
}

fn voice_state(user: i64, channel: i64) -> String {
    json!({"type": "voice_state", "payload": {
        "channel_id": channel, "user_id": user, "username": format!("u{user}"),
        "muted": false, "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false,
    }})
    .to_string()
}

/// A `voice_state` that takes another user to a new channel also says they
/// left the old one; the user's own move does not.
#[tokio::test(start_paused = true)]
async fn a_voice_state_that_moves_someone_else_signals_the_leave() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(ME, 11));
    h.server.inject(&voice_state(2, 12));
    let mut seen = Vec::new();
    while seen.len() < 5 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        match sig {
            VoiceSignal::State(row) => {
                seen.push(("state", row.user_id.get(), row.channel_id.get()));
            }
            VoiceSignal::Left { channel, user } => {
                seen.push(("left", user.get(), channel.get()));
            }
            _ => {}
        }
    }
    assert_eq!(
        seen,
        [
            ("state", ME, 10),
            ("state", 2, 10),
            ("state", ME, 11),
            ("left", 2, 10),
            ("state", 2, 12),
        ]
    );
    h.finish().await;
}

fn announce(user: i64, key: &str) -> String {
    json!({"type": "voice_e2ee_announce", "payload": {
        "user_id": user, "public_key": key, "signature": "c2ln", "key_slots": true,
    }})
    .to_string()
}

/// The voice queue overflows while peers announce: the resync that follows
/// carries the latest announce of each peer in this user's channel, so no
/// peer key is lost. Announces from another channel and over the server's
/// limits are not kept.
#[tokio::test(start_paused = true)]
async fn a_resync_carries_the_latest_announce_of_each_peer() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while these arrive.
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(3, 11));
    h.server.inject(&announce(2, "b2xk"));
    h.server.inject(&announce(3, "b3RoZXI="));
    h.server.inject(&announce(2, "bmV3"));
    h.server.inject(&announce(2, &"A".repeat(129)));
    h.until("frames applied", Duration::from_secs(5), |h| {
        h.handle
            .counters()
            .voice_frames_refused
            .load(Ordering::SeqCst)
            == 1
    })
    .await;
    let mut announces = None;
    for _ in 0..40 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync { announces: a, .. } = sig {
            announces = Some(a);
            break;
        }
    }
    let announces = announces.expect("a resync");
    let keys: Vec<(i64, &str)> = announces
        .iter()
        .map(|a| (a.user_id.get(), a.public_key.as_str()))
        .collect();
    assert_eq!(keys, vec![(2, "bmV3")]);
    h.finish().await;
}

/// A peer's announce without its own identity key carries the member's
/// published key (the protocol's verify rule), live and in a resync; a key
/// the announce carries is never replaced, and a member with none leaves
/// the announce as it came.
#[tokio::test(start_paused = true)]
async fn an_announce_without_an_identity_key_gets_the_members_key() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for (id, key) in [
        (2, Some("bWVtYmVyMg==")),
        (3, Some("bWVtYmVyMw==")),
        (4, None),
    ] {
        let mut user = json!({"id": id, "username": format!("u{id}"), "role_ids": []});
        if let Some(k) = key {
            user["identity_public_key"] = json!(k);
        }
        h.server
            .broadcast("member_join", json!({"user": user, "status": "online"}));
    }
    h.server.inject(&voice_state(ME, 10));
    for id in [2, 3, 4] {
        h.server.inject(&voice_state(id, 10));
    }
    h.server.inject(&announce(2, "a2V5Mg=="));
    h.server.inject(
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 3, "public_key": "a2V5Mw==", "signature": "c2ln",
            "identity_public_key": "b3du",
        }})
        .to_string(),
    );
    h.server.inject(&announce(4, "a2V5NA=="));
    let mut live = Vec::new();
    while live.len() < 3 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Announce(a) = sig {
            live.push((a.user_id.get(), a.identity_public_key.clone()));
        }
    }
    let want = vec![
        (2, Some("bWVtYmVyMg==".to_owned())),
        (3, Some("b3du".to_owned())),
        (4, None),
    ];
    assert_eq!(live, want);
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    let resync = loop {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync {
            announces, lost, ..
        } = sig
        {
            assert!(!lost, "an asked-for resync is not lossy");
            break announces;
        }
    };
    let keys: Vec<_> = resync
        .iter()
        .map(|a| (a.user_id.get(), a.identity_public_key.clone()))
        .collect();
    assert_eq!(keys, want);
    h.finish().await;
}

async fn next_announce(h: &mut Harness) -> (i64, Option<String>) {
    loop {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Announce(a) = sig {
            return (a.user_id.get(), a.identity_public_key.clone());
        }
    }
}

fn user_update(id: i64, key: &str) -> serde_json::Value {
    json!({"user_id": id, "username": format!("u{id}"), "identity_public_key": key})
}

/// A member's published identity key that changes after their announce
/// came is signalled again with that announce: a key published after a
/// keyless announce, and a new key replacing the one filled in. An
/// announce carrying its own key is not signalled again.
#[tokio::test(start_paused = true)]
async fn a_members_new_identity_key_is_signalled_with_their_announce() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for id in [2, 3] {
        h.server.broadcast(
            "member_join",
            json!({"user": {"id": id, "username": format!("u{id}"), "role_ids": []},
                   "status": "online"}),
        );
    }
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(3, 10));
    h.server.inject(&announce(2, "a2V5Mg=="));
    h.server.inject(
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 3, "public_key": "a2V5Mw==", "signature": "c2ln",
            "identity_public_key": "b3du",
        }})
        .to_string(),
    );
    assert_eq!(next_announce(&mut h).await, (2, None));
    assert_eq!(next_announce(&mut h).await, (3, Some("b3du".to_owned())));
    // The key is published after the announce.
    h.server
        .broadcast("user_update", user_update(3, "bmV3Mw=="));
    h.server
        .broadcast("user_update", user_update(2, "Zmlyc3Q="));
    assert_eq!(
        next_announce(&mut h).await,
        (2, Some("Zmlyc3Q=".to_owned()))
    );
    // A new key replaces the one filled in.
    h.server
        .broadcast("user_update", user_update(2, "c2Vjb25k"));
    assert_eq!(
        next_announce(&mut h).await,
        (2, Some("c2Vjb25k".to_owned()))
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(sig) = h.voice.try_recv() {
        assert!(
            !matches!(sig, VoiceSignal::Announce(_)),
            "nothing else is signalled again: {sig:?}"
        );
    }
    h.finish().await;
}

/// The `voice_roster` of a join is applied as every state, every key, then
/// every watch set; a key for a member of the roster is signalled after that
/// member's state.
#[tokio::test(start_paused = true)]
async fn a_voice_roster_frame_signals_states_keys_then_watch_sets() {
    let mut h = Harness::mem(server());
    h.connected().await;
    while h.voice.try_recv().is_ok() {}
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(10),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    h.server.inject(
        &json!({"type": "voice_roster", "payload": {
            "channel_id": 10,
            "states": [
                {"channel_id": 10, "user_id": 2, "username": "b", "muted": false,
                 "deafened": false, "camera": false, "screenshare": false,
                 "server_muted": false, "server_deafened": false}
            ],
            "keys": [{"user_id": 2, "public_key": "a2V5", "signature": "c2ln"}],
            "watching": [{"user_id": 2, "user_ids": [5]}],
        }})
        .to_string(),
    );
    let mut got = Vec::new();
    while got.len() < 5 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        got.push(match sig {
            VoiceSignal::Token { .. } => "token".to_owned(),
            VoiceSignal::State(r) => format!("state {}", r.user_id.get()),
            VoiceSignal::Announce(a) => format!("key {}", a.user_id.get()),
            VoiceSignal::Watching(w) => format!("watching {}", watched(&w)),
            other => format!("{other:?}"),
        });
    }
    assert_eq!(
        got,
        ["token", "state 7", "state 2", "key 2", "watching 2:[5]"]
    );
    h.finish().await;
}

/// Watch sets as `who:[screens]`, with `+music` for a listener.
fn watched(sets: &[VoiceWatching]) -> String {
    let set = |w: &VoiceWatching| {
        let screens: Vec<_> = w.user_ids.iter().map(|u| u.get()).collect();
        let music = w.music_id.map(|u| format!("+{}", u.get()));
        format!(
            "{}:{screens:?}{}",
            w.user_id.get(),
            music.unwrap_or_default()
        )
    };
    sets.iter().map(set).collect::<Vec<_>>().join(" ")
}

/// Who watches and listens follows the frames of this user's own channel,
/// each change once; who leaves is out of it, and after a resume it stays until
/// the roster replaces it.
#[tokio::test(start_paused = true)]
async fn who_watches_and_listens_follows_the_channel() {
    async fn sets(h: &mut Harness) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(Some(sig)) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await
        {
            if let VoiceSignal::Watching(w) = sig {
                out.push(watched(&w));
            }
        }
        out
    }
    let watching =
        |payload: Value| json!({"type": "voice_watching", "payload": payload}).to_string();
    let mut h = Harness::mem(server());
    h.connected().await;
    for (user, channel) in [(ME, 10), (2, 10), (3, 10), (4, 11)] {
        let state: Value = serde_json::from_str(&voice_state(user, channel)).unwrap();
        h.server.broadcast("voice_state", state["payload"].clone());
    }
    assert_eq!(sets(&mut h).await, [""; 0]);
    h.server
        .inject(&watching(json!({"user_id": 2, "user_ids": [ME]})));
    h.server
        .inject(&watching(json!({"user_id": 2, "user_ids": [ME]})));
    h.server.inject(&watching(
        json!({"user_id": 3, "user_ids": [], "music_id": ME}),
    ));
    h.server
        .inject(&watching(json!({"user_id": 4, "user_ids": [ME]})));
    h.server
        .inject(&watching(json!({"user_id": ME, "user_ids": [2]})));
    assert_eq!(sets(&mut h).await, ["2:[7]", "2:[7] 3:[]+7"]);
    h.server
        .inject(&watching(json!({"user_id": 3, "user_ids": []})));
    assert_eq!(sets(&mut h).await, ["2:[7]"]);
    h.server.inject(
        &json!({"type": "voice_leave", "payload": {"channel_id": 10, "user_id": 2}}).to_string(),
    );
    assert_eq!(sets(&mut h).await, [""]);

    h.server
        .inject(&watching(json!({"user_id": 3, "user_ids": [ME]})));
    assert_eq!(sets(&mut h).await, ["3:[7]"]);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_ne!(h.auths()[1]["payload"]["last_seq"], 0, "a resume");
    assert_eq!(sets(&mut h).await, [""; 0], "still known");
    // The roster after it names who still does: nobody.
    let nobody = json!({"channel_id": 10, "states": [], "keys": [], "watching": []});
    h.server
        .inject(&json!({"type": "voice_roster", "payload": nobody}).to_string());
    assert_eq!(sets(&mut h).await, [""]);
    h.finish().await;
}

/// A call frame is written to the open socket as it comes, with no other
/// command before it; with the socket down it is dropped and counted,
/// never queued.
#[tokio::test(start_paused = true)]
async fn call_frames_are_written_only_to_an_open_socket() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let speak = || {
        SessionCommand::VoiceFrame(VoiceFrame::Speak(VoiceSpeak {
            speaking: Some(true),
        }))
    };
    h.handle.command(speak()).unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames_of(TOKEN, "voice_speak").len() == 1
    })
    .await;
    assert_eq!(
        h.server.client_frames_of(TOKEN, "voice_speak")[0]["payload"],
        json!({"speaking": true})
    );
    h.conn().fail_next_dials(1000);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    h.handle.command(speak()).unwrap();
    h.until("dropped", Duration::from_secs(5), |h| {
        h.handle
            .counters()
            .voice_frames_unsent
            .load(Ordering::SeqCst)
            == 1
    })
    .await;
    assert_eq!(h.server.client_frames_of(TOKEN, "voice_speak").len(), 1);
    h.finish().await;
}

/// The voice queue is full when a join is answered: the `voice_token` is
/// parked and the peers' states and keys that follow are dropped. A resync
/// carrying them comes after the token, so the call it makes gets its keys.
#[tokio::test(start_paused = true)]
async fn keys_dropped_behind_a_parked_token_follow_it() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while these arrive.
    h.server.inject(
        &json!({"type": "voice_token", "payload": {
            "channel_id": 10, "token": "t", "url": "/livekit", "is_key_holder": false,
        }})
        .to_string(),
    );
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&announce(2, "a2V5"));
    h.until("frames applied", Duration::from_secs(5), |h| {
        h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 3
    })
    .await;
    let mut order = Vec::new();
    for _ in 0..10 {
        let Ok(Some(sig)) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await
        else {
            break;
        };
        order.push(match sig {
            VoiceSignal::Token { .. } => "token".to_owned(),
            VoiceSignal::Resync { announces, .. } => format!("resync {}", announces.len()),
            VoiceSignal::Ready { .. } => "ready".to_owned(),
            other => format!("{other:?}"),
        });
    }
    let token = order.iter().position(|s| s == "token").expect("the token");
    assert!(
        order[token + 1..].iter().any(|s| s == "resync 1"),
        "a resync with the key follows the token: {order:?}"
    );
    h.finish().await;
}

/// A call frame carries its own id: an error answering it is never read as
/// a refusal of the join still outstanding.
#[tokio::test(start_paused = true)]
async fn an_error_answering_a_call_frame_never_fails_the_join() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.hold_voice_tokens = true);
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(20),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    h.handle
        .command(SessionCommand::VoiceFrame(VoiceFrame::Speak(VoiceSpeak {
            speaking: Some(true),
        })))
        .unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames_of(TOKEN, "voice_speak").len() == 1
    })
    .await;
    let id = h.server.client_frames_of(TOKEN, "voice_speak")[0]["id"].clone();
    assert!(id.is_string(), "the frame carries an id");
    while h.voice.try_recv().is_ok() {}
    h.server.inject(
        &json!({"type": "error", "id": id, "payload": {"code": "RATE_LIMITED", "message": "slow down"}})
            .to_string(),
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(sig) = h.voice.try_recv() {
        assert!(
            !matches!(sig, VoiceSignal::JoinFailed { .. }),
            "the join was not refused"
        );
    }
    h.finish().await;
}

/// The roster kinds `voice_state` and `voice_leave` that enter the session
/// task leave the accumulator as `VoiceRosterChanged` carrying the whole
/// roster; the same row again sends none.
#[tokio::test(start_paused = true)]
async fn voice_frames_reach_the_accumulator_as_roster_deltas() {
    use owncord_core::DeltaKind;
    let mut h = Harness::mem(server());
    h.connected().await;
    h.pump();
    let rosters = |h: &mut Harness| -> Vec<Vec<i64>> {
        h.acc
            .take_all()
            .iter()
            .flat_map(|g| g.deltas.iter())
            .filter_map(|d| match &d.kind {
                DeltaKind::VoiceRosterChanged { roster, .. } => {
                    Some(roster.iter().map(|r| r.user_id.get()).collect())
                }
                _ => None,
            })
            .collect()
    };
    h.server.inject(&voice_state(2, 10));
    let mut seen = Vec::new();
    h.until("a roster delta", Duration::from_secs(10), |h| {
        seen.extend(rosters(h));
        !seen.is_empty()
    })
    .await;
    assert_eq!(seen, [vec![2]]);
    h.server.inject(&voice_state(2, 10));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(rosters(&mut h).is_empty(), "the same row again");
    h.server.inject(
        &json!({"type": "voice_leave", "payload": {"channel_id": 10, "user_id": 2}}).to_string(),
    );
    let mut seen = Vec::new();
    h.until("the leave", Duration::from_secs(10), |h| {
        seen.extend(rosters(h));
        !seen.is_empty()
    })
    .await;
    assert_eq!(seen, [Vec::<i64>::new()]);
    h.finish().await;
}
