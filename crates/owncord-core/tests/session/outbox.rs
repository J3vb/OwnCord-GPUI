//! What the viewer sends: resends, pacing, slow mode and refusals.

use std::time::Duration;

use owncord_core::{ConnectionState, FailReason, MessageKey, RowState, SessionCommand, WindowKey};
use owncord_proto::{ClientMessageId, WsErrorCode};
use serde_json::json;

use crate::SessionHarness;
use crate::common::{Harness, ch, server};

#[tokio::test(start_paused = true)]
async fn outbox_resends_once_with_the_same_id_across_a_full_resync() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.script(|s| s.swallow_sends = true);
    let ticket = h.handle.send_message(ch(1), "hello".to_owned()).unwrap();
    let cmid = ticket.result.await.unwrap().unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames("chat_send").len() == 1
    })
    .await;
    // The echo is visible before the server answers.
    h.pump();
    assert_eq!(h.view.windows[&WindowKey(ch(1))].len(), 1);
    h.server.script(|s| {
        s.swallow_sends = false;
        s.force_full = true;
    });
    h.server.cut_all();
    h.until("acked", Duration::from_secs(60), |h| {
        h.server.message_ids(1).len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    assert_eq!(sends.len(), 2, "exactly one re-send");
    assert_eq!(
        sends[0]["payload"]["client_message_id"],
        sends[1]["payload"]["client_message_id"]
    );
    assert_eq!(
        sends[1]["payload"]["client_message_id"],
        json!(cmid.to_string())
    );
    let id = h.server.message_ids(1)[0];
    h.window(1, &[id]).await;
    h.pump();
    assert_eq!(
        h.view.windows[&WindowKey(ch(1))].len(),
        1,
        "echo reconciled, no duplicate"
    );
    h.finish().await;
}

/// Slow mode holds the viewer back from each message the server takes, and
/// again from one it refuses for coming too soon.
#[tokio::test(start_paused = true)]
async fn slow_mode_counts_from_the_server_s_answer() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.inject(
        &json!({"type": "channel_create", "payload": {"id": 40, "name": "slow", "type": "text",
            "position": 9, "slow_mode": 30, "can_bypass_slow_mode": false}})
        .to_string(),
    );
    h.until("the slow channel", Duration::from_secs(5), |h| {
        h.pump();
        h.view.channels.len() == 4
    })
    .await;
    h.window(40, &[]).await;
    assert!(h.view.slow.is_empty());

    h.handle.send_message(ch(40), "one".to_owned()).unwrap();
    h.until("taken", Duration::from_secs(5), |h| {
        h.pump();
        h.view.slow.contains_key(&ch(40))
    })
    .await;
    let first = h.view.slow[&ch(40)];

    tokio::time::advance(Duration::from_secs(5)).await;
    h.server.script(|s| s.refuse_sends = Some("SLOW_MODE"));
    h.handle.send_message(ch(40), "two".to_owned()).unwrap();
    h.until("refused", Duration::from_secs(5), |h| {
        h.pump();
        h.view.slow[&ch(40)] > first
    })
    .await;
    h.finish().await;
}

/// What was typed offline goes out inside the server's rate limit and slow
/// mode, in order and without a refusal; also over a connection that drops
/// halfway.
#[tokio::test(start_paused = true)]
async fn messages_typed_offline_go_out_paced() {
    let slow = server();
    slow.patch_channel(2, &json!({"slow_mode": 5, "can_bypass_slow_mode": false}));
    let mut h = Harness::mem(slow);
    h.connected().await;
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    h.conn().fail_next_dials(1);
    let mut tickets = Vec::new();
    for i in 0..30 {
        let t = h.handle.send_message(ch(1), format!("{i}")).unwrap();
        tickets.push(t);
    }
    for i in 0..3 {
        let t = h.handle.send_message(ch(2), format!("slow {i}")).unwrap();
        tickets.push(t);
    }
    for t in tickets {
        t.result.await.unwrap().unwrap();
    }
    h.connected().await;
    h.until("half", Duration::from_secs(10), |h| {
        h.server.message_ids(1).len() >= 12
    })
    .await;
    h.server.cut_all();
    h.until("everything", Duration::from_secs(90), |h| {
        h.server.message_ids(1).len() == 30 && h.server.message_ids(2).len() == 3
    })
    .await;
    // In the order they were typed, each once.
    let mut texts: Vec<String> = Vec::new();
    for f in h.server.client_frames("chat_send") {
        let p = &f["payload"];
        let text = p["content"].as_str().unwrap().to_owned();
        if p["channel_id"] == 1 && !texts.contains(&text) {
            texts.push(text);
        }
    }
    assert_eq!(texts, (0..30).map(|i| i.to_string()).collect::<Vec<_>>());
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.pump();
    assert!(
        h.view.windows[&WindowKey(ch(1))]
            .iter()
            .all(|r| r.state == owncord_core::RowState::Delivered),
        "nothing was refused"
    );
    h.finish().await;
}

/// A refused send stays as a failed row; Retry sends the same message
/// again, also when pressed offline, and Delete takes the row away.
#[tokio::test(start_paused = true)]
async fn a_refused_send_is_retried_under_its_id_or_deleted() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.script(|s| s.refuse_sends = Some("SLOW_MODE"));
    let state = |h: &mut Harness, id: ClientMessageId| {
        h.pump();
        h.view.windows[&WindowKey(ch(1))]
            .iter()
            .find(|r| r.key == MessageKey::Local(id))
            .map(|r| r.state)
    };
    let failed = Some(RowState::Failed(FailReason::Refused(Some(
        WsErrorCode::SlowMode,
    ))));
    let mut ids = Vec::new();
    for text in ["again", "never mind"] {
        let ticket = h.handle.send_message(ch(1), text.to_owned()).unwrap();
        let id = ticket.result.await.unwrap().unwrap();
        h.until("refused", Duration::from_secs(5), |h| {
            state(h, id) == failed
        })
        .await;
        ids.push(id);
    }

    h.handle
        .command(SessionCommand::Discard { id: ids[1] })
        .unwrap();
    h.until("deleted", Duration::from_secs(5), |h| {
        state(h, ids[1]).is_none()
    })
    .await;

    h.server.script(|s| s.refuse_sends = None);
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    let (reply, retried) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::Retry { id: ids[0], reply })
        .unwrap();
    assert_eq!(retried.await.unwrap(), Ok(()));
    assert_eq!(state(&mut h, ids[0]), Some(RowState::Pending));
    h.connected().await;
    h.until("sent", Duration::from_secs(60), |h| {
        h.server.message_ids(1).len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    let last = &sends[sends.len() - 1]["payload"];
    assert_eq!(last["client_message_id"], json!(ids[0].to_string()));
    assert_eq!(last["content"], "again");
    let id = h.server.message_ids(1)[0];
    h.window(1, &[id]).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_message_queued_before_the_first_ready_takes_the_servers_clock() {
    const SERVER_NOW: u64 = 1_800_000_000_000 - 3_600_000;
    let mut h = Harness::mem(server());
    h.conn().fail_next_dials(1);
    h.server.script(|s| {
        s.ready_patches
            .push_back(json!({"server_time_ms": SERVER_NOW}))
    });
    let ticket = h.handle.send_message(ch(1), "early".to_owned()).unwrap();
    let first = ticket.result.await.unwrap().unwrap();
    h.until("written", Duration::from_secs(60), |h| {
        h.server.client_frames("chat_send").len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    let wire = sends[0]["payload"]["client_message_id"].as_str().unwrap();
    let written = ClientMessageId::parse(wire).unwrap();
    assert_ne!(written, first);
    assert!(written.millis().abs_diff(SERVER_NOW) < 60_000, "{wire}");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_outbox_gives_up_failed_messages_of_a_channel_that_is_gone() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.refuse_sends = Some("FORBIDDEN"));
    for i in 0..64 {
        let t = h.handle.send_message(ch(2), format!("{i}")).unwrap();
        t.result.await.unwrap().unwrap();
    }
    h.until("refused", Duration::from_secs(60), |h| {
        h.server.client_frames("chat_send").len() == 64
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let full = h.handle.send_message(ch(1), "full".to_owned()).unwrap();
    assert!(full.result.await.unwrap().is_err());
    h.server.broadcast("channel_delete", json!({"id": 2}));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let room = h.handle.send_message(ch(1), "room".to_owned()).unwrap();
    assert!(room.result.await.unwrap().is_ok());
    h.finish().await;
}
