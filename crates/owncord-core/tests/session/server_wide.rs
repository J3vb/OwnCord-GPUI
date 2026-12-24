//! What concerns the whole server: pins, emoji, stickers and a large
//! `ready`.

use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_testserver::FakeServer;
use serde_json::json;

use crate::SessionHarness;
use crate::common::{Harness, ME, TOKEN, ch, server};

#[tokio::test(start_paused = true)]
async fn server_wide_frames_reach_the_view_and_an_older_pin_list_is_ignored() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.until(
        "default policies from auth_ok",
        Duration::from_secs(10),
        |h| {
            h.pump();
            h.view.policies.is_some()
        },
    )
    .await;
    let pins = |ids: &[i64], rev: u64| {
        json!({"type": "sidebar_pins_update", "payload": {"channel_ids": ids, "rev": rev}})
            .to_string()
    };
    h.server.inject(&pins(&[2, 1], 5));
    h.server.inject(&pins(&[2], 4));
    h.server.inject(
        &json!({"type": "nsfw_ack", "payload": {"channel_id": 2, "acknowledged": true}})
            .to_string(),
    );
    h.server.inject(
        &json!({"type": "upload_policy", "payload": {"blocked_extensions": ["exe"], "allowed_extensions": []}})
            .to_string(),
    );
    h.server.broadcast(
        "emoji_update",
        json!({"emoji": [{"id": 3, "shortcode": "wave", "url": "/api/v1/emoji/3/image"}]}),
    );
    h.until("frames applied", Duration::from_secs(10), |h| {
        h.pump();
        h.view.emoji.len() == 1
    })
    .await;
    assert_eq!(h.view.sidebar_pins, [ch(2), ch(1)]);
    assert!(
        h.view
            .channels
            .iter()
            .any(|c| c.id == ch(2) && c.nsfw_acknowledged)
    );
    let policies = h.view.policies.clone().unwrap();
    assert_eq!(policies.upload.blocked_extensions, ["exe"]);
    assert_eq!(
        h.handle.counters().decode_failures.load(Ordering::SeqCst),
        0
    );
    h.finish().await;
}

/// F5b: neither set is in `ready`, so each `ready` reads the emoji and
/// sticker lists; a reconnect reads them again and an emoji added while
/// the session was away shows.
#[tokio::test]
async fn each_ready_reads_the_emoji_and_sticker_lists() {
    let emoji = |id: i64, code: &str| json!({"id": id, "shortcode": code, "url": format!("/api/v1/emoji/{id}/image")});
    let s = server();
    s.set_assets(
        vec![emoji(3, "wave")],
        vec![json!({"id": 1, "name": "Hello", "emoji": null, "url": "/api/v1/stickers/1/image"})],
    );
    let mut h = Harness::mem(s);
    h.connected().await;
    h.until("lists read", Duration::from_secs(10), |h| {
        h.pump();
        h.view.emoji.len() == 1 && h.view.stickers.len() == 1
    })
    .await;
    assert_eq!(&*h.view.stickers[0].name, "Hello");

    h.server
        .set_assets(vec![emoji(3, "wave"), emoji(4, "blob")], Vec::new());
    h.server.cut_all();
    h.until(
        "read again after the reconnect",
        Duration::from_secs(20),
        |h| {
            h.pump();
            h.view.emoji.len() == 2 && h.view.stickers.is_empty()
        },
    )
    .await;
    assert!(h.server.emoji_reads() >= 2);
    assert_eq!(&*h.view.emoji[0].shortcode, "blob");
    h.finish().await;
}

/// A list that could not be read is asked for again after a reconnect that
/// replays events and brings no `ready`.
#[tokio::test(start_paused = true)]
async fn an_emoji_list_that_failed_is_read_after_a_resume() {
    let s = server();
    s.set_assets(vec![json!("not an emoji")], Vec::new());
    let mut h = Harness::mem(s);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    assert_eq!((h.server.emoji_reads(), h.view.emoji.len()), (1, 0));

    let wave = json!({"id": 3, "shortcode": "wave", "url": "/api/v1/emoji/3/image"});
    h.server.set_assets(vec![wave], Vec::new());
    for emoji_reads in [2, 2] {
        let auths = h.auths().len();
        h.server.cut_all();
        h.until("resumed", Duration::from_secs(60), |h| {
            h.auths().len() > auths
        })
        .await;
        h.connected().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        h.pump();
        assert_eq!(h.view.emoji.len(), 1);
        assert_eq!(h.server.emoji_reads(), emoji_reads, "read once");
    }
    h.finish().await;
}

/// The measurement server (B3): its whole `ready` is accepted.
#[tokio::test(start_paused = true)]
async fn a_populated_server_reaches_the_client() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "owl");
    server.populate(100, 500);
    let mut h = Harness::mem(server);
    h.connected().await;
    h.until("members and channels", Duration::from_secs(5), |h| {
        h.pump();
        h.view.members.len() == 500 && h.view.channels.len() == 103
    })
    .await;
    h.finish().await;
}
