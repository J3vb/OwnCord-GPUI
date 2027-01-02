//! What a session asks again, and what counts again after a change.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{MessageKey, ReplyTo, SessionCommand, VisiblePanes, WallClock as _, WindowKey};
use owncord_proto::{ClientMessageId, MessageId, SessionId};
use owncord_testserver::MemConnector;
use serde_json::json;
use tokio::time::Instant;

use crate::SessionHarness;
use crate::common::{Harness, ch, server};
use crate::windows::HeldHistory;

/// A VPN, a container network or a new IPv6 address while all is well.
#[tokio::test(start_paused = true)]
async fn each_new_network_only_asks_whether_the_connection_still_works() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for _ in 0..3 {
        h.handle.command(SessionCommand::NetworkUp).unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
    assert_eq!(h.conn().dials(), 1);
    // The same question finds a connection that died.
    h.server.freeze_all();
    let asked = Instant::now();
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_secs(120), |h| {
        h.conn().dials() >= 2
    })
    .await;
    let waited = *h.conn().dial_times().last().unwrap() - asked;
    assert!(waited <= Duration::from_secs(17), "{waited:?}");
    h.connected().await;
    h.finish().await;
}

/// No history could be read when the channel was opened, only a live message
/// came: the rest is read once history answers, by itself or with the page the
/// reader scrolls to, and the channel counts as read.
#[tokio::test(start_paused = true)]
async fn a_channel_that_opened_without_history_is_read_again() {
    for scrolls in [false, true] {
        let server = server();
        let a = server.post(1, 2, "before");
        let conn = MemConnector::new(server.clone());
        let history = HeldHistory::new(server.history());
        history.fail_next.store(1000, Ordering::SeqCst);
        let mut h = Harness::with(server, Arc::new(conn.clone()), history.clone());
        h.conn = Some(conn);
        h.connected().await;
        let b = h.server.post(1, 2, "live");
        h.window(1, &[b]).await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(h.ids(1), [b], "nothing could be read");
        assert!(h.server.client_frames("mark_read").is_empty());

        history.fail_next.store(0, Ordering::SeqCst);
        let start = Instant::now();
        if scrolls {
            let window = WindowKey(ch(1));
            h.handle
                .command(SessionCommand::LoadOlder { window })
                .unwrap();
        }
        h.window(1, &[a, b]).await;
        h.until("read", Duration::from_secs(5), |h| {
            (h.server.client_frames("mark_read").last())
                .is_some_and(|f| f["payload"]["message_id"] == b)
        })
        .await;
        assert_eq!(start.elapsed() < Duration::from_secs(5), scrolls);
        h.finish().await;
    }
}

/// The PC clock was an hour behind and is set right while connected: ids stay
/// on the server's time, and a reply refused meanwhile can be sent again, still
/// as a reply.
#[tokio::test(start_paused = true)]
async fn a_clock_set_right_while_connected_keeps_ids_on_the_servers_time() {
    const HOUR: u64 = 3_600_000;
    let server = server();
    let parent = server.post(1, 2, "before");
    let mut h = Harness::mem(server);
    let started = Instant::now();
    h.server.script(|s| {
        s.ready_patches
            .push_back(json!({"server_time_ms": h.clock.now_ms() + HOUR}));
        s.refuse_sends = Some("BAD_REQUEST");
    });
    let server_at_start = h.clock.now_ms() + HOUR;
    h.connected().await;
    let sent = |h: &Harness, n: usize| {
        let sends = h.server.client_frames("chat_send");
        assert_eq!(sends.len(), n);
        let wire = sends[n - 1]["payload"]["client_message_id"]
            .as_str()
            .unwrap();
        ClientMessageId::parse(wire).unwrap()
    };
    let near = |id: ClientMessageId, ahead: u64| {
        let passed = u64::try_from(started.elapsed().as_millis()).unwrap();
        id.millis().abs_diff(server_at_start + passed + ahead) < 60_000
    };

    h.clock.jump(HOUR);
    let to = ReplyTo {
        id: MessageId::new(parent).unwrap(),
        ping: true,
    };
    h.handle
        .send_reply(ch(1), "early".to_owned(), Some(to))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let refused = sent(&h, 1);
    assert!(near(refused, HOUR), "the client cannot know yet");
    // The next heartbeat finds the step.
    tokio::time::sleep(Duration::from_secs(31)).await;
    h.server.script(|s| s.refuse_sends = None);
    h.pump();
    let key = h.view.windows[&WindowKey(ch(1))].last().unwrap().key;
    let MessageKey::Local(again) = key else {
        unreachable!("{key:?}")
    };
    assert_ne!(again, refused);
    let (reply, retried) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::Retry { id: again, reply })
        .unwrap();
    retried.await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    sent(&h, 2);
    let retry = &h.server.client_frames("chat_send")[1]["payload"];
    assert_eq!(retry["reply_to"].as_i64(), Some(parent));
    assert_eq!(retry["reply_ping"].as_bool(), Some(true));
    h.handle.send_message(ch(1), "late".to_owned()).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(near(sent(&h, 3), 0));
    assert!(sent(&h, 3) != refused && h.auths().len() == 1);
    h.finish().await;
}

/// The PC clock is set right after the server answered and before it told its
/// time: that time counts, and the step is not taken off once more.
#[tokio::test(start_paused = true)]
async fn a_clock_set_right_before_ready_counts_once() {
    const HOUR: u64 = 3_600_000;
    let mut h = Harness::mem(server());
    let started = Instant::now();
    let server_at_start = h.clock.now_ms() + HOUR;
    h.server.script(|s| {
        s.hold_ready = true;
        s.ready_patches
            .push_back(json!({"server_time_ms": server_at_start}));
    });
    h.until("auth", Duration::from_secs(5), |h| h.auths().len() == 1)
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.clock.jump(HOUR);
    h.server.release_ready();
    h.connected().await;
    // Two heartbeats, which look for a step.
    tokio::time::sleep(Duration::from_secs(65)).await;
    h.handle.send_message(ch(1), "hi".to_owned()).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let sends = h.server.client_frames("chat_send");
    let wire = sends[0]["payload"]["client_message_id"].as_str().unwrap();
    let passed = u64::try_from(started.elapsed().as_millis()).unwrap();
    let id = ClientMessageId::parse(wire).unwrap();
    assert!(id.millis().abs_diff(server_at_start + passed) < 60_000);
    h.finish().await;
}

/// A purge or a ban takes every loaded message while older ones exist: they
/// are read by themselves, also when a page was on its way.
#[tokio::test(start_paused = true)]
async fn a_conversation_emptied_by_deletes_reads_what_is_left() {
    for paging in [false, true] {
        let server = server();
        let old: Vec<i64> = (0..120).map(|_| server.post_unheard(1, 2, "old")).collect();
        let conn = MemConnector::new(server.clone());
        let history = HeldHistory::new(server.history());
        let mut h = Harness::with(server, Arc::new(conn.clone()), history.clone());
        h.conn = Some(conn);
        h.connected().await;
        h.window(1, &old[20..]).await;
        if paging {
            history.open.send_replace(false);
            let window = WindowKey(ch(1));
            let older = SessionCommand::LoadOlder { window };
            h.handle.command(older).unwrap();
            h.until("page", Duration::from_secs(5), |_| history.held() == 1)
                .await;
        }
        for id in &old[20..] {
            h.server.delete(1, *id);
        }
        h.until("empty", Duration::from_secs(5), |h| {
            !h.ids(1).contains(&old[20])
        })
        .await;
        history.open.send_replace(true);
        h.window(1, &old[..20]).await;
        h.finish().await;
    }
}

/// The last channel of a server that is behind another one is taken away and
/// given back: the server ended the subscription, so its hints count, and
/// opening it asks for its messages again.
#[tokio::test(start_paused = true)]
async fn a_channel_given_back_behind_another_server_counts_again() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let focuses = |h: &Harness| -> Vec<i64> {
        (h.server.client_frames("channel_focus").iter())
            .map(|f| f["payload"]["channel_id"].as_i64().unwrap())
            .collect()
    };
    h.until("focus", Duration::from_secs(5), |h| focuses(h) == [1])
        .await;
    let here = *h.panes.borrow();
    h.panes.send_replace(VisiblePanes {
        session_id: SessionId::new(2),
        ..VisiblePanes::default()
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.server.broadcast("channel_delete", json!({"id": 1}));
    h.server.broadcast(
        "channel_create",
        json!({"id": 1, "name": "general", "type": "text", "position": 0}),
    );
    h.server.inject(
        &json!({"type": "channel_activity", "payload": {"channels":
            [{"channel_id": 1, "message_id": 900, "author_id": 2,
                "mentions_you": false, "mentions_everyone": false}]}})
        .to_string(),
    );
    h.until("unread", Duration::from_secs(5), |h| {
        h.pump();
        (h.view.unread.get(&ch(1))).is_some_and(|u| u.unread == 1)
    })
    .await;
    h.panes.send_replace(here);
    h.until("focus again", Duration::from_secs(5), |h| {
        focuses(h) == [1, 1]
    })
    .await;
    h.finish().await;
}
