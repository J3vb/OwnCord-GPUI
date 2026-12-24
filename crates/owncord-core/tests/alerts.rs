//! Alert inputs (design note `docs/architecture-notes/platform.md` section
//! 5): the session offers live `chat_message`s, new `channel_activity`
//! entries and `mention_count` changes, never a resume's replayed frames.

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

mod common;

use std::sync::Arc;
use std::time::Duration;

use owncord_core::presence::PresenceChange;
use owncord_core::{AlertSink, SessionCommand, WallClock};
use owncord_proto::WsErrorCode;
use owncord_proto::payloads::UserStatus;
use owncord_testserver::MemConnector;
use serde_json::json;

use common::{Collect, Harness, ME, panes, server};

/// A session that offers its alerts to [`Collect`].
trait AlertsHarness {
    fn new() -> Self;
    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool);
    async fn connected(&mut self);
    fn post(&self, channel: i64, id: i64, ago_ms: u64);
    fn unsequenced(&self, kind: &str, payload: serde_json::Value);
}

impl AlertsHarness for Harness {
    fn new() -> Self {
        let server = server();
        let conn = MemConnector::new(server.clone());
        let alerts = Arc::new(Collect::default());
        let mut h = Harness::spawn(server, panes(), 64, |p| {
            p.connector = Arc::new(conn.clone());
            p.alerts = Some(alerts.clone() as Arc<dyn AlertSink>);
        });
        h.conn = Some(conn);
        h.alerts = alerts;
        h
    }

    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool) {
        self.wait(what, Duration::from_secs(120), f).await;
    }

    async fn connected(&mut self) {
        self.until("connected", |h| h.is_connected()).await;
    }

    /// A sequenced `chat_message` from user 2, sent `ago_ms` before now.
    fn post(&self, channel: i64, id: i64, ago_ms: u64) {
        let sent = self.clock.now_ms() - ago_ms;
        let at = jiff::Timestamp::from_millisecond(i64::try_from(sent).unwrap()).unwrap();
        self.server.broadcast(
            "chat_message",
            json!({"id": id, "channel_id": channel, "user": {"id": 2, "username": "u"},
                "content": "x", "timestamp": at.strftime("%Y-%m-%d %H:%M:%S").to_string()}),
        );
    }

    fn unsequenced(&self, kind: &str, payload: serde_json::Value) {
        self.server
            .inject(&json!({"type": kind, "payload": payload}).to_string());
    }
}

#[tokio::test(start_paused = true)]
async fn a_live_message_is_offered_and_a_replayed_one_is_not() {
    let mut h = Harness::new();
    h.connected().await;
    h.post(1, 100, 0);
    h.until("live message", |h| h.alerts.messages() == [100])
        .await;
    // Missed while offline: replayed on resume, stamped before it.
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.post(2, 101, 1_000);
    h.until("resume", |h| h.server.client_frames("auth").len() >= 2)
        .await;
    h.connected().await;
    // The server's times are whole seconds: a message in the same second as
    // the resume cannot be told from a missed one.
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.post(2, 102, 0);
    h.until("message after the resume", |h| {
        h.alerts.messages().contains(&102)
    })
    .await;
    assert_eq!(h.alerts.messages(), [100, 102], "101 was replayed");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn activity_offers_only_entries_newer_than_the_channel_knew() {
    let mut h = Harness::new();
    h.connected().await;
    let entry = |c: i64, m: i64| {
        json!({"channel_id": c, "message_id": m, "author_id": 2,
            "mentions_you": false, "mentions_everyone": false})
    };
    h.unsequenced(
        "channel_activity",
        json!({"channels": [entry(2, 50), entry(99, 7)]}),
    );
    h.until("activity", |h| h.alerts.activity().len() == 2)
        .await;
    h.unsequenced(
        "channel_activity",
        json!({"channels": [entry(2, 50), entry(2, 49), entry(2, 52), entry(2, 51), entry(99, 7)]}),
    );
    h.until("second activity", |h| h.alerts.activity().len() > 2)
        .await;
    assert_eq!(
        h.alerts.activity(),
        [(2, 50), (99, 7), (2, 52)],
        "a seen or older entry is not offered, within a frame too"
    );
    h.finish().await;
}

/// Followed threads are not counted by the channel list: what was last heard
/// of each is remembered beside the others.
#[tokio::test(start_paused = true)]
async fn a_repeated_hint_for_one_of_two_untracked_ids_is_not_new() {
    let mut h = Harness::new();
    h.connected().await;
    for (c, m) in [(98, 7), (99, 8), (98, 7), (98, 9)] {
        let entry = json!({"channel_id": c, "message_id": m, "author_id": 2,
            "mentions_you": false, "mentions_everyone": false});
        h.unsequenced("channel_activity", json!({"channels": [entry]}));
    }
    h.until("the last hint", |h| h.alerts.activity().contains(&(98, 9)))
        .await;
    assert_eq!(h.alerts.activity(), [(98, 7), (99, 8), (98, 9)]);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_mention_total_change_carries_the_previous_total() {
    let mut h = Harness::new();
    h.connected().await;
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 2}));
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 2}));
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 1}));
    h.unsequenced("mention_count", json!({"channel_id": 99, "count": 3}));
    h.until("mention totals", |h| h.alerts.mentions().len() >= 3)
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        h.alerts.mentions(),
        [(2, 0, 2), (2, 2, 1), (99, 0, 3)],
        "an unchanged total offers nothing; an untracked id (a thread) starts from 0"
    );
    h.finish().await;
}

/// A custom status the server refuses is said, with the reason. Edge cases:
/// a status alone and one that only came too soon say nothing.
#[tokio::test(start_paused = true)]
async fn a_refused_custom_status_is_said() {
    let mut h = Harness::new();
    h.connected().await;
    let set = |h: &Harness, text: Option<&str>| {
        h.handle
            .command(SessionCommand::SetPresence(PresenceChange {
                status: Some(UserStatus::Dnd),
                custom_status: text.map(str::to_owned),
                ..PresenceChange::default()
            }))
            .unwrap();
    };
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.server.script(|s| s.refuse_status = Some("TIMED_OUT"));
    h.server.spend_presence_budget(ME);
    set(&h, Some("lunch"));
    h.until("too soon", |h| sent(h) == 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.alerts.refused(), [], "it waits for the next window");
    h.until("refused", |h| !h.alerts.refused().is_empty()).await;
    assert_eq!(h.alerts.refused(), [Some(WsErrorCode::TimedOut)]);
    set(&h, None);
    h.until("status alone", |h| sent(h) == 3).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.alerts.refused().len(), 1);
    h.finish().await;
}
