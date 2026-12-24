//! What the panes on screen send: focus, read marks and typing.

use std::time::Duration;

use owncord_core::{ConnectionState, SessionCommand};
use serde_json::json;

use crate::SessionHarness;
use crate::common::{Harness, ch, server};

/// The viewer's typing goes out once an interval per channel, never where
/// they may not send, and what was typed while offline is not sent later.
#[tokio::test(start_paused = true)]
async fn typing_is_spaced_per_channel_and_never_sent_late() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.inject(
        &json!({"type": "channel_create", "payload": {"id": 40, "name": "news",
            "type": "text", "position": 9, "can_send": false}})
        .to_string(),
    );
    h.until("the read-only channel", Duration::from_secs(5), |h| {
        h.pump();
        h.view.channels.len() == 4
    })
    .await;
    let typed = |h: &Harness| -> Vec<i64> {
        h.server
            .client_frames("typing_start")
            .iter()
            .map(|f| f["payload"]["channel_id"].as_i64().unwrap())
            .collect()
    };
    let say = |h: &Harness, channel: i64| {
        h.handle
            .command(SessionCommand::Typing {
                channel: ch(channel),
            })
            .unwrap();
    };
    for _ in 0..5 {
        say(&h, 1);
    }
    say(&h, 40);
    say(&h, 2);
    h.until("both channels", Duration::from_secs(1), |h| {
        typed(h) == [1, 2]
    })
    .await;
    tokio::time::sleep(Duration::from_millis(3200)).await;
    say(&h, 1);
    h.until("the next interval", Duration::from_secs(1), |h| {
        typed(h) == [1, 2, 1]
    })
    .await;

    tokio::time::sleep(Duration::from_millis(3200)).await;
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    say(&h, 1);
    h.connected().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(typed(&h), [1, 2, 1], "nothing typed offline goes out");
    say(&h, 1);
    h.until("typing again", Duration::from_secs(1), |h| {
        typed(h) == [1, 2, 1, 1]
    })
    .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn focus_changed_while_offline_is_sent_after_auth_ok() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.conn().fail_next_dials(2);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.panes.send_modify(|p| p.main_channel = Some(ch(2)));
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["active_channel_id"], 2);
    h.until("focus", Duration::from_secs(5), |h| {
        h.server
            .client_frames("channel_focus")
            .last()
            .is_some_and(|f| f["payload"]["channel_id"] == 2)
    })
    .await;
    // Live delivery now follows the new focus.
    let m = h.server.post(2, 2, "two");
    h.window(2, &[m]).await;
    h.finish().await;
}

/// A `thread_focus` over the server's budget is asked again for the thread
/// that is open by then; the refusal of an older one is left alone.
#[tokio::test(start_paused = true)]
async fn a_rate_limited_thread_focus_is_sent_again() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("thread_focus");
    let refuse = |h: &Harness, frame: &serde_json::Value| {
        h.server.inject(
            &json!({
                "type": "error",
                "id": frame["id"],
                "payload": {"code": "RATE_LIMITED", "message": "slow down"},
            })
            .to_string(),
        );
    };
    for thread in [50, 51] {
        h.panes.send_modify(|p| p.thread = Some(ch(thread)));
        h.until("focus", Duration::from_secs(5), |h| {
            sent(h)
                .last()
                .is_some_and(|f| f["payload"]["thread_id"] == thread)
        })
        .await;
    }
    let frames = sent(&h);
    refuse(&h, &frames[0]);
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h).len(), 2, "not the newest");
    refuse(&h, &frames[1]);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(sent(&h).len(), 2, "not at once");
    h.until("again", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    assert_eq!(sent(&h)[2]["payload"]["thread_id"], 51);
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h).len(), 3, "once");
    h.finish().await;
}

/// What the server answers to a focus or a read mark names that frame, so
/// it is never taken for the answer to a waiting voice join.
#[tokio::test(start_paused = true)]
async fn focus_and_read_marks_carry_an_id() {
    let mut h = Harness::mem_opts(server(), |p| p.thread = Some(ch(2)), 256);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    for kind in ["channel_focus", "thread_focus", "mark_read"] {
        h.until(kind, Duration::from_secs(10), |h| {
            !h.server.client_frames(kind).is_empty()
        })
        .await;
        assert!(h.server.client_frames(kind)[0]["id"].is_string(), "{kind}");
    }
    h.finish().await;
}
