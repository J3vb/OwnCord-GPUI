//! Signing in, resuming and ending: what a connection replays, asks again
//! or gives up on, in memory and over TLS.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{ConnectionState, SessionCommand, TerminalReason, TransportConnector};
use owncord_testserver::TlsFake;
use serde_json::json;
use tokio::time::Instant;

use crate::common::{Harness, TOKEN, server};
use crate::{SessionHarness, assert_strictly_increasing};

#[tokio::test(start_paused = true)]
async fn fresh_connect_applies_ready_and_opens_the_window() {
    let server = server();
    let a = server.post(1, 2, "one");
    let b = server.post(1, 2, "two");
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a, b]).await;
    h.pump();
    assert_eq!(h.view.channels.len(), 3);
    let auth = &h.auths()[0]["payload"];
    assert_eq!(auth["last_seq"], 0);
    assert_eq!(auth["epoch"], u64::from(owncord_proto::PROTOCOL_EPOCH));
    assert_eq!(auth["active_channel_id"], 1);
    // Live messages arrive in order.
    let c = h.server.post(1, 2, "three");
    h.window(1, &[a, b, c]).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn resume_replays_missed_events_from_the_buffer() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    let seq_before = h.server.seq();
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    let b = h.server.post(1, 2, "b");
    let c = h.server.post(1, 2, "c");
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.window(1, &[a, b, c]).await;
    assert_eq!(h.auths()[1]["payload"]["last_seq"], seq_before);
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn replay_none_with_a_lower_seq_starts_a_new_epoch() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for i in 0..5 {
        h.server.post(1, 2, &format!("old {i}"));
    }
    h.until("old rows", Duration::from_secs(10), |h| h.ids(1).len() == 5)
        .await;
    // The server process restarts with its counter back at 0.
    h.server.restart_process(0);
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["last_seq"], 5);
    // seq 1 of the new epoch must apply, not count as a duplicate.
    let fresh = h.server.post(1, 2, "new");
    assert_eq!(h.server.seq(), 1);
    h.until("new row", Duration::from_secs(10), |h| {
        h.ids(1).last() == Some(&fresh)
    })
    .await;
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    // The next resume asks from the new epoch's watermark.
    h.server.cut_all();
    h.until("third auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 3
    })
    .await;
    assert_eq!(h.auths()[2]["payload"]["last_seq"], 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_stalled_consumer_loses_nothing_and_stays_ordered() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    // Nobody drains the accumulator while 500 frames arrive.
    let mut ids = Vec::new();
    for i in 0..500 {
        ids.push(h.server.post(1, 2, &format!("m{i}")));
    }
    h.until("applied", Duration::from_secs(30), |h| {
        h.handle.counters().applied.load(Ordering::SeqCst) >= 500
    })
    .await;
    assert!(h.acc.merged_count() > 0, "groups were merged while stalled");
    let rows = h.ids(1);
    assert_eq!(rows, ids);
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    assert_eq!(h.auths().len(), 1, "a slow consumer never drops the socket");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_cseq_gap_resumes_from_the_applied_watermark() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    let watermark = h.server.seq();
    h.server.script(|s| s.skip_cseq = true);
    let b = h.server.post(1, 2, "b");
    h.until("gap resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    assert_eq!(h.handle.counters().cseq_gaps.load(Ordering::SeqCst), 1);
    // The connection stayed open and applied the frame that showed the gap;
    // the resume names that watermark, asks for full state, and the server
    // answers with `ready` (protocol.md "Delivery guarantee").
    assert_eq!(h.auths()[1]["payload"]["last_seq"], watermark + 1);
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.window(1, &[a, b]).await;
    let c = h.server.post(1, 2, "c");
    h.window(1, &[a, b, c]).await;
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn the_first_sequenced_frame_must_have_cseq_1() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    let msg = json!({"type": "chat_message", "seq": 1, "cseq": 2, "payload": {
        "id": 50, "channel_id": 1, "user": {"id": 2, "username": "u"},
        "content": "x", "timestamp": "2026-12-16 00:00:00"}});
    h.server.inject(&msg.to_string());
    h.until("gap", Duration::from_secs(5), |h| {
        h.handle.counters().cseq_gaps.load(Ordering::SeqCst) == 1
    })
    .await;
    h.until("gap resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn session_replaced_on_the_current_attempt_is_terminal() {
    let mut h = Harness::mem(server());
    h.connected().await;
    // The same device session signs in elsewhere (a newer socket).
    let _other = h.server.virtual_device(TOKEN);
    h.server
        .inject(r#"{"type":"error","payload":{"code":"SESSION_REPLACED","message":"replaced"}}"#);
    h.until("terminal", Duration::from_secs(5), |h| {
        h.state() == ConnectionState::Terminal(TerminalReason::SessionReplaced)
    })
    .await;
    let dials = h.conn().dials();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(
        h.conn().dials(),
        dials,
        "no redial after a terminal outcome"
    );
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn auth_failure_is_terminal_without_retry() {
    let server = server();
    server.script(|s| s.reject_auth = true);
    let mut h = Harness::mem(server);
    h.until("terminal", Duration::from_secs(30), |h| {
        h.state() == ConnectionState::Terminal(TerminalReason::AuthFailed)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.conn().dials(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn epoch_refusal_is_terminal_and_names_the_epochs() {
    let server = server();
    server.script(|s| s.refuse_epoch = true);
    let mut h = Harness::mem(server);
    h.until("terminal", Duration::from_secs(30), |h| {
        matches!(
            h.state(),
            ConnectionState::Terminal(TerminalReason::EpochUnsupported { .. })
        )
    })
    .await;
    let ConnectionState::Terminal(TerminalReason::EpochUnsupported { server, .. }) = h.state()
    else {
        unreachable!()
    };
    assert_eq!(server, 3);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.conn().dials(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_sequenced_frame_asks_for_full_state() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    // A sequenced chat_message whose payload does not decode.
    h.server
        .broadcast_wrong("chat_message", json!({"id": "not a number"}));
    h.until("resync", Duration::from_secs(60), |h| h.auths().len() >= 2)
        .await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    assert!(h.handle.counters().decode_failures.load(Ordering::SeqCst) >= 1);
    h.connected().await;
    let b = h.server.post(1, 2, "b");
    h.window(1, &[a, b]).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_ready_is_said_and_the_full_state_asked_again() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 2].into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    for dial in 1..=2 {
        h.until("unreadable", Duration::from_secs(60), |h| {
            matches!(h.state(), ConnectionState::Unreadable { .. }) && h.auths().len() == dial
        })
        .await;
    }
    // The third one is read, and the window fills.
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    assert_eq!(h.auths()[2]["payload"]["full_state"], true);
    // Settled: a later drop resumes.
    h.server.cut_all();
    h.until("resume", Duration::from_secs(60), |h| h.auths().len() == 4)
        .await;
    assert_eq!(h.auths()[3]["payload"].get("full_state"), None);
    h.finish().await;
}

/// The server takes `last_seq: 0` for a client that starts afresh and ends
/// its call: a redial whose last `ready` was not read carries the old one.
/// The state stays "unreadable or trying" until a `ready` was read.
#[tokio::test(start_paused = true)]
async fn an_unreadable_ready_on_a_resync_keeps_the_last_seq() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    h.server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 2].into();
        s.patches_are_wrong = true;
    });
    h.server.restart_process(0);
    let mut seen = Vec::new();
    h.until("a readable ready", Duration::from_secs(120), |h| {
        let state = h.state();
        if h.auths().len() > 2 {
            seen.push(state.clone());
        }
        h.auths().len() == 4 && matches!(state, ConnectionState::Connected { .. })
    })
    .await;
    let connected = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
    assert_eq!(seen.iter().filter(|s| connected(s)).count(), 1, "{seen:?}");
    let last: Vec<_> = h
        .auths()
        .iter()
        .map(|a| a["payload"]["last_seq"].clone())
        .collect();
    assert_eq!(last, [0, 1, 1, 1]);
    let b = h.server.post(1, 2, "b");
    h.until("the new row", Duration::from_secs(10), |h| {
        h.ids(1).last() == Some(&b)
    })
    .await;
    h.finish().await;
}

/// The server sends `ready` once a connection, right after `auth_ok`. A
/// later one changes nothing on that connection: a new one starts afresh.
#[tokio::test(start_paused = true)]
async fn a_second_ready_starts_a_new_connection() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let ready = json!({"capabilities": {}, "channels": []});
    h.server.broadcast_wrong("ready", ready);
    h.until("a new connection", Duration::from_secs(60), |h| {
        h.auths().len() == 2
    })
    .await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.connected().await;
    // The channels it did not list are still there.
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    h.finish().await;
}

/// A server that stays unreadable is not hammered, and Retry now still
/// works.
#[tokio::test(start_paused = true)]
async fn waits_after_an_unreadable_ready_grow_and_can_be_cut_short() {
    let server = server();
    server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 5].into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    let mut retry_at = None;
    h.until("a long wait", Duration::from_secs(300), |h| {
        if let ConnectionState::Unreadable { retry_at: at } = h.state()
            && h.auths().len() == 5
        {
            retry_at = Some(at);
        }
        retry_at.is_some()
    })
    .await;
    let left = retry_at.unwrap() - Instant::now().into_std();
    assert!(left > Duration::from_secs(1), "{left:?}");
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.auths().len() == 6
    })
    .await;
    h.connected().await;
    h.finish().await;
}

/// The network comes back twice, further apart than a wake waits for its
/// answer: the first was answered, so the second gets that time anew.
#[tokio::test(start_paused = true)]
async fn a_second_wake_keeps_a_connection_that_answers() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for _ in 0..2 {
        h.handle.command(SessionCommand::NetworkUp).unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    assert_eq!(h.conn().dials(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_bad_entry_in_ready_costs_only_itself() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| {
        s.ready_patches = vec![json!({
            "dm_channels": [{"channel_id": "?"}],
            "roles": [{"id": 4, "name": "member"}, {"id": "?"}],
        })]
        .into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.view.channels.len(), 3);
    assert_eq!(h.view.roles.len(), 1);
    assert_eq!(h.auths().len(), 1, "no redial");
    let failures = &h.handle.counters().decode_failures;
    assert_eq!(failures.load(Ordering::SeqCst), 2);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unknown_replay_source_still_connects() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| s.auth_ok_patch = Some(json!({"replay_source": "archive"})));
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a]).await;
    let b = h.server.post(1, 2, "b");
    h.window(1, &[a, b]).await;
    assert_eq!(h.auths().len(), 1);
    h.finish().await;
}

/// A server with very many members: its `ready` is over the cap of every
/// other frame.
#[tokio::test]
async fn a_large_ready_signs_in_over_tls() {
    let s = server();
    let pad = "x".repeat(owncord_proto::MAX_WS_MESSAGE_BYTES);
    s.script(|s| {
        s.ready_patches.push_back(json!({ "pad": pad }));
        s.patches_are_wrong = true;
    });
    let fake = TlsFake::start(s).await.unwrap();
    let a = fake.server.post(1, 2, "over tls");
    let (transport, _pins) = fake.transport(&fake.fingerprint()).unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.auths().len(), 1);
    h.finish().await;
}

/// Edge case 1: the network drops in the middle of a resume replay. The
/// client retries with backoff and resumes from the applied watermark; the
/// list shows no gap and no duplicate.
#[tokio::test(start_paused = true)]
async fn edge_case_1_network_drop_mid_resume() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let mut all = Vec::new();
    for i in 0..20 {
        all.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &all).await;

    // Offline: 150 messages arrive meanwhile.
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    for i in 0..150 {
        all.push(h.server.post(1, 2, &format!("while away {i}")));
    }
    // The next connection drops after auth_ok and 60 replayed frames, and
    // the dial after that fails once more.
    h.server.script(|s| s.cut_after_frames = Some(61));
    h.until("first resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.until("cut mid-replay", Duration::from_secs(60), |h| {
        h.conn().dials() >= 3
    })
    .await;
    h.conn().fail_next_dials(1);
    h.until("second resume", Duration::from_secs(120), |h| {
        h.auths().len() >= 3
    })
    .await;
    h.connected().await;
    h.window(1, &all).await;

    let auths = h.auths();
    let first = auths[1]["payload"]["last_seq"].as_u64().unwrap();
    let second = auths[2]["payload"]["last_seq"].as_u64().unwrap();
    assert!(
        second > first,
        "the second resume starts after what was applied"
    );
    assert!(
        second < h.server.seq(),
        "the cut came before the replay ended"
    );
    let ids = h.ids(1);
    assert_strictly_increasing(&ids);
    assert_eq!(ids, h.server.message_ids(1));
    // Backoff was used between the failed dial and the retry.
    let times = h.conn().dial_times();
    assert!(
        times
            .windows(2)
            .any(|w| w[1] - w[0] >= Duration::from_secs(1))
    );
    h.finish().await;
}

/// The real transport: TLS with a pinned rcgen certificate, then a pin
/// change pauses the session until the user confirms.
#[tokio::test]
async fn real_tls_connect_and_pin_change_pause() {
    let fake = TlsFake::start(server()).await.unwrap();
    let a = fake.server.post(1, 2, "over tls");
    let (transport, _pins) = fake.transport(&fake.fingerprint()).unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.connected().await;
    h.window(1, &[a]).await;
    let b = fake.server.post(1, 2, "live");
    h.window(1, &[a, b]).await;
    h.finish().await;

    // A different pin: the handshake is refused before any byte and the
    // session pauses for the user's decision.
    let (transport, pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    let ConnectionState::Paused(pending) = h.state() else {
        unreachable!()
    };
    assert_eq!(pending.fingerprint(), fake.fingerprint());
    pins.confirm(&pending).unwrap();
    h.handle.command(SessionCommand::ResumeAfterCert).unwrap();
    h.connected().await;
    h.finish().await;
}
