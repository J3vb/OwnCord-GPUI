//! The fake server against the recording of the real one
//! (`fixtures/server-shapes.json`): whatever the fake sends on its own has
//! the real server's keys, kinds of value and time layout. The recording is
//! checked against the real server by `a_used_account_and_the_recorded_shapes`
//! (`crates/owncord-realserver-tests`).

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

use owncord_core::{HistoryQuery, RequestDecision, SearchRequest, SearchSort, ThreadQuery};
use owncord_proto::{ChannelId, DmRequestId, MessageId, UserId};
use owncord_testserver::{FakeServer, Shapes, VirtualDevice};
use serde_json::json;

const ALICE: i64 = 2;
const BOB: i64 = 3;

fn device(server: &FakeServer, token: &str) -> VirtualDevice {
    let d = server.virtual_device(token);
    d.send(
        "auth",
        json!({"token": token, "epoch": owncord_proto::PROTOCOL_EPOCH}),
    );
    d.send("channel_focus", json!({"channel_id": 1}));
    d
}

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

fn user(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// Everything the fake sends on its own is in the real server's shape.
#[tokio::test]
async fn the_fake_sends_what_the_real_server_sends() {
    let server = FakeServer::new();
    server.add_account("a", ALICE, "alice");
    server.add_account("a2", ALICE, "alice");
    server.add_account("b", BOB, "bob");
    let (a, b) = (device(&server, "a"), device(&server, "b"));

    let say = |d: &VirtualDevice, extra: serde_json::Value| {
        let mut p = json!({"channel_id": 1, "content": "hello"});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        d.send("chat_send", p);
        *server.message_ids(1).last().unwrap()
    };
    let cmid = "1794657600000:00000000-0000-4000-8000-000000000001";
    let first = say(&a, json!({"client_message_id": cmid}));
    say(&a, json!({"client_message_id": cmid}));
    let gone = say(&b, json!({}));
    say(&a, json!({"reply_to": gone}));
    say(&b, json!({"reply_to": first}));
    server.post(1, 9, "from elsewhere");
    a.send("chat_edit", json!({"message_id": first, "content": "hi"}));
    b.send("chat_delete", json!({"message_id": gone}));
    a.send("chat_edit", json!({"message_id": 999, "content": "hi"}));
    b.send("reaction_add", json!({"message_id": first, "emoji": "👍"}));
    b.send("reaction_add", json!({"message_id": first, "emoji": "🎉"}));
    b.send(
        "reaction_remove",
        json!({"message_id": first, "emoji": "🎉"}),
    );

    let on = |mid: i64| json!({"channel_id": 1, "message_id": mid, "name": "Plan"});
    a.send("thread_create", on(first));
    b.send("thread_create", on(first));
    let thread = 9_000;
    a.send(
        "thread_update",
        json!({"thread_id": thread, "name": "Plans"}),
    );
    for follow in [true, false] {
        b.send(
            "thread_follow",
            json!({"thread_id": thread, "follow": follow}),
        );
    }
    let second = say(&a, json!({}));
    a.send("thread_create", on(second));
    a.send("thread_delete", json!({"thread_id": thread + 1}));

    let dm = server.add_dm(9, 1);
    server.announce_dm(dm);
    server.post_dm(dm, 9, "psst");
    server.add_dm_request(ALICE, 11, "hi, a question");
    let request = server.add_dm_request(ALICE, 12, "hi");
    let alone = server.add_group(ALICE, &[ALICE], "Just me");

    let dms = server.dms_for(ALICE);
    dms.list_requests().await.unwrap();
    let request = DmRequestId::new(request).unwrap();
    dms.decide_request(request, RequestDecision::Accept)
        .await
        .unwrap();
    let made = dms
        .create_group(vec![user(BOB), user(9)], String::new())
        .await
        .unwrap();
    let group = made.channel_id;
    dms.rename_group(group, "Trip".into()).await.unwrap();
    dms.remove_member(group, user(9)).await.unwrap();
    dms.remove_member(group, user(BOB)).await.unwrap();
    dms.rename_group(ch(alone), "Me".into()).await.unwrap();
    dms.open(user(20)).await.unwrap();
    dms.list().await.unwrap();

    let history = server.history_for(ALICE);
    let mid = MessageId::new(first).unwrap();
    history.set_pinned(ch(1), mid, true).await.unwrap();
    history.fetch(ch(1), HistoryQuery::Latest).await.unwrap();
    history.around(ch(1), mid).await.unwrap();
    history.fetch(group, HistoryQuery::Latest).await.unwrap();
    history.pins(ch(1)).await.unwrap();
    history.reaction_users(ch(1), mid, "👍").await.unwrap();
    let query = ThreadQuery::default();
    history.threads(ch(1), query).await.unwrap();
    history.thread(ch(thread)).await.unwrap();
    let search = SearchRequest {
        query: "hello".into(),
        channel: None,
        before: None,
        sort: SearchSort::Recent,
        limit: 20,
        tz: None,
    };
    server.search().search(search).await.unwrap();

    a.send("voice_join", json!({"channel_id": 10}));
    let a2 = device(&server, "a2");
    a2.send("voice_join", json!({"channel_id": 10}));
    server.add_account("b2", BOB, "bob");
    let late = device(&server, "b2");
    late.send("ping", json!({}));
    a2.send("voice_leave", json!({}));

    // A DM call, moves between voice channels, statuses, and what the server
    // says of itself.
    b.send("presence_update", json!({"status": "dnd"}));
    let status = json!({"status": "dnd", "custom_status": "in a meeting"});
    a.send("presence_update", status);
    let call = server.add_dm(BOB, 0);
    a.send("voice_join", json!({"channel_id": call}));
    a.send("call_ring", json!({"channel_id": call}));
    b.send("call_decline", json!({"channel_id": call}));
    server.script(|s| s.join_to_create = vec![(11, 12)]);
    let to = json!({"user_id": ALICE, "to_channel_id": 10});
    b.send("voice_mod_move", to);
    a.send("voice_join", json!({"channel_id": 11}));
    a.send("voice_join", json!({"channel_id": 10}));
    let out = json!({"user_id": ALICE, "channel_id": 10});
    b.send("voice_mod_kick", out);
    let stranger = device(&server, "nobody's");
    let old = server.virtual_device("a");
    old.send("auth", json!({"token": "a", "epoch": 1}));
    server.restart_notice(5, 0);

    let mut sent = server.reply_shapes();
    // Null has the right shape too.
    let mut line_told = false;
    for mut d in [a, b, a2, late, stranger, old] {
        for f in d.received() {
            sent.observe(f["type"].as_str().unwrap(), &f["payload"]);
            line_told |= f["payload"]["custom_status"] == "in a meeting";
        }
    }
    assert!(line_told, "a status line reaches the others");
    let differences = sent.differences(&Shapes::recorded());
    assert_eq!(differences, Vec::<String>::new());

    // The check above says nothing about a frame that was never sent.
    let sent: Vec<&str> = sent.names().collect();
    for name in [
        "auth_ok",
        "ready",
        "chat_message",
        "chat_edited",
        "dm_channel_open",
        "dm_request",
        "thread_follow_update",
        "voice_state",
        "auth_error",
        "presence",
        "call_incoming",
        "call_declined",
        "voice_moved",
        "voice_disconnected",
        "server_restart",
        "GET messages",
        "GET dms",
        "GET threads",
        "GET search",
    ] {
        assert!(sent.contains(&name), "{name} not sent");
    }
}
