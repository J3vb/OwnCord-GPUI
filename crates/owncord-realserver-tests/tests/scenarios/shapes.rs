//! A used account: what the real server sends for it, held against the
//! recording the fake server follows, and read by the client.

use owncord_testserver::Shapes;
use serde_json::json;

use crate::frames;
use crate::harness::raw::RawClient;
use crate::harness::{Device, Server, password_sign_in};
use crate::media::silent_wav;

/// The account of someone who has used the server: threads they follow, a
/// group DM everyone else left, files, reactions, pins, a labelled channel
/// they did not accept. Records the shape of every frame and reply on the
/// way and checks it against the recording the fake server is held to; then
/// the client signs in as that account and must read all of it.
///
/// `OWNCORD_RECORD_SHAPES=1` writes the recording instead of checking it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_used_account_and_the_recorded_shapes() {
    let server = Server::start_with_voice().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let general = seeded.general.get();
    let voice = seeded.voice.get();

    let mut owner = RawClient::connect(&t, "owner").await;
    let mut alice = RawClient::connect(&t, "alice").await;
    let mut bob = RawClient::connect(&t, "bob").await;
    let me = |v: &serde_json::Value| v["id"].as_i64().unwrap();
    let alice_id = me(&alice.get("GET auth/me", "/api/v1/auth/me").await);
    let bob_id = me(&bob.get("GET auth/me", "/api/v1/auth/me").await);
    let owner_id = me(&owner.get("GET auth/me", "/api/v1/auth/me").await);

    // Nobody has the channel open: activity hints instead of messages.
    owner.say(general, "before anyone looks", json!({})).await;
    alice.wait("channel_activity").await;
    for c in [&mut owner, &mut alice, &mut bob] {
        c.send("channel_focus", json!({"channel_id": general}))
            .await;
        c.send("ping", json!({})).await;
        c.wait("pong").await;
    }

    // Messages, with a file, a reply and a mention.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let cmid = format!("{now}:00000000-0000-4000-8000-000000000001");
    let first = alice
        .say(general, "hello @bob", json!({"client_message_id": cmid}))
        .await;
    bob.wait("chat_message").await;
    alice
        .say(general, "hello @bob", json!({"client_message_id": cmid}))
        .await;
    let file = alice.upload("tone.wav", "audio/wav", &silent_wav()).await;
    let with_file = alice
        .say(general, "listen", json!({"attachments": [file]}))
        .await;
    let reply = bob
        .say(
            general,
            "nice",
            json!({"reply_to": with_file, "reply_ping": true}),
        )
        .await;
    alice.wait("chat_message").await;
    let gone = bob.say(general, "wrong channel", json!({})).await;
    alice
        .say(general, "which one?", json!({"reply_to": gone}))
        .await;
    alice
        .send(
            "chat_edit",
            json!({"message_id": first, "content": "hello @bob!"}),
        )
        .await;
    bob.wait("chat_edited").await;
    bob.send("chat_delete", json!({"message_id": gone})).await;
    alice.wait("chat_deleted").await;
    for kind in ["reaction_add", "reaction_remove", "reaction_add"] {
        bob.send(kind, json!({"message_id": first, "emoji": "👍"}))
            .await;
        alice.wait("reaction_update").await;
    }
    let pin = format!("/api/v1/channels/{general}/pins/{first}");
    owner.write("POST pins", "POST", &pin, json!({})).await;
    alice.wait("chat_pinned").await;
    alice
        .send("chat_edit", json!({"message_id": 999_999, "content": "x"}))
        .await;
    alice.wait("error").await;

    // Threads: one empty, one with posts, one deleted.
    let mut threads = Vec::new();
    for (on, name) in [(first, "Greetings"), (with_file, "Tone"), (reply, "Nice")] {
        let p = json!({"channel_id": general, "message_id": on, "name": name});
        alice.send("thread_create", p).await;
        let ok = alice.wait("thread_create_ok").await;
        threads.push(ok["thread"]["id"].as_i64().unwrap());
        alice.wait("thread_changed").await;
    }
    let p = json!({"channel_id": general, "message_id": first, "name": "Mine"});
    bob.send("thread_create", p).await;
    bob.wait("error").await;
    bob.say(threads[1], "in the thread, @alice", json!({}))
        .await;
    alice.wait("thread_follow_update").await;
    alice
        .send(
            "thread_update",
            json!({"thread_id": threads[1], "name": "Tones"}),
        )
        .await;
    alice.wait("thread_update_ok").await;
    // The post itself is announced a moment later, or with the rename.
    while alice.wait("thread_changed").await["thread"]["last_message_at"].is_null() {}
    for follow in [true, false] {
        owner
            .send(
                "thread_follow",
                json!({"thread_id": threads[1], "follow": follow}),
            )
            .await;
        owner.wait("thread_follow_ok").await;
        owner.wait("thread_follow_update").await;
    }
    owner
        .send("thread_delete", json!({"thread_id": threads[2]}))
        .await;
    alice.wait("thread_deleted").await;

    // DMs: a request that is accepted, a 1:1 with a message, a group its
    // other members leave, one that stays, one nobody wrote in.
    let dm = bob
        .write(
            "POST dms",
            "POST",
            "/api/v1/dms",
            json!({"recipient_id": alice_id}),
        )
        .await;
    bob.say(dm["channel_id"].as_i64().unwrap(), "hi", json!({}))
        .await;
    let request = me(&alice.wait("dm_request").await);
    alice.get("GET dm-requests", "/api/v1/dm-requests").await;
    let accept = format!("/api/v1/dm-requests/{request}/accept");
    alice
        .write("POST dm-requests", "POST", &accept, json!({}))
        .await;
    alice.wait("dm_channel_open").await;
    let stranger = owner
        .write(
            "POST dms",
            "POST",
            "/api/v1/dms",
            json!({"recipient_id": bob_id}),
        )
        .await["channel_id"]
        .as_i64()
        .unwrap();
    owner.say(stranger, "hi, a question", json!({})).await;
    let group = json!({"recipient_ids": [bob_id, owner_id], "name": ""});
    let mut groups = Vec::new();
    for _ in 0..3 {
        let g = alice
            .write("POST dms/group", "POST", "/api/v1/dms/group", group.clone())
            .await;
        groups.push(g["channel_id"].as_i64().unwrap());
        bob.wait("dm_channel_open").await;
        owner.wait("dm_channel_open").await;
    }
    alice.say(groups[1], "all here", json!({})).await;
    let kept = format!("/api/v1/dms/{}", groups[1]);
    alice
        .write("PATCH dms", "PATCH", &kept, json!({"name": "Us"}))
        .await;
    bob.wait("dm_channel_open").await;
    let bobs_seat = format!("{kept}/members/{bob_id}");
    alice
        .write("DELETE dms", "DELETE", &bobs_seat, json!({}))
        .await;
    bob.wait("dm_channel_close").await;
    let left = format!("/api/v1/dms/{}", groups[0]);
    bob.write("DELETE dms", "DELETE", &left, json!({})).await;
    owner.write("DELETE dms", "DELETE", &left, json!({})).await;
    let rename = json!({"name": "Just me"});
    alice.write("PATCH dms", "PATCH", &left, rename).await;

    // A labelled channel alice did not accept.
    let made = json!({"name": "after-dark", "type": "text"});
    let made = owner
        .write("POST admin channels", "POST", "/admin/api/channels", made)
        .await;
    let dark = made["id"].as_i64().unwrap();
    alice.wait("channel_create").await;
    let path = format!("/admin/api/channels/{dark}");
    owner
        .write(
            "PATCH admin channels",
            "PATCH",
            &path,
            json!({"nsfw": true}),
        )
        .await;
    alice.wait("channel_update").await;
    let ack = format!("/api/v1/channels/{dark}/nsfw-acknowledgement");
    owner.write("PUT nsfw", "PUT", &ack, json!({})).await;
    owner.say(dark, "for those who accepted", json!({})).await;
    loop {
        let hint = alice.wait("channel_activity").await;
        let rows = hint["channels"].as_array().unwrap();
        if let Some(r) = rows.iter().find(|r| r["channel_id"] == dark) {
            assert!(r.get("author_id").is_none(), "{r}");
            break;
        }
    }

    // One call per account: the second device takes it from the first.
    let mut second = RawClient::connect(&t, "alice").await;
    for c in [&mut alice, &mut second] {
        c.send("voice_join", json!({"channel_id": voice})).await;
        c.wait("voice_token").await;
        c.wait("voice_state").await;
    }
    alice.wait("voice_disconnected").await;
    let mut late = RawClient::connect(&t, "bob").await;
    late.send("ping", json!({})).await;
    late.wait("pong").await;
    second.send("voice_leave", json!({})).await;
    bob.wait("voice_leave").await;

    // The reads.
    let messages = format!("/api/v1/channels/{general}/messages?limit=50");
    alice.get("GET messages", &messages).await;
    let around = format!("/api/v1/channels/{general}/messages/around/{first}?limit=50");
    alice.get("GET messages around", &around).await;
    let pins = format!("/api/v1/channels/{general}/pins");
    alice.get("GET pins", &pins).await;
    for group in &groups[..2] {
        let messages = format!("/api/v1/channels/{group}/messages");
        alice.get("GET messages", &messages).await;
    }
    let users = format!("/api/v1/channels/{general}/messages/{first}/reactions/%F0%9F%91%8D/users");
    alice.get("GET reaction users", &users).await;
    let list = format!("/api/v1/channels/{general}/threads");
    alice.get("GET threads", &list).await;
    for id in &threads[..2] {
        alice
            .get("GET thread", &format!("/api/v1/threads/{id}"))
            .await;
    }
    alice.get("GET search", "/api/v1/search?q=hello").await;
    alice.get("GET dms", "/api/v1/dms").await;
    bob.get("GET dm-requests", "/api/v1/dm-requests").await;

    // The same device again: a resume, then the full state of a used
    // account.
    let resumed = alice.again(alice.last_seq().saturating_sub(3)).await;
    alice.wait("error").await;
    let full = resumed.again(0).await;

    // The client itself, signing in to that account.
    let mut device = Device::new("alice");
    let token = password_sign_in(&t, "alice").await;
    device.connect(t.clone(), token, seeded.general).await;
    device.wait_delivered(seeded.general, "listen").await;
    device.assert_protocol_clean();
    let row = device.with_content(seeded.general, "listen").remove(0);
    let now = jiff::Timestamp::now();
    let at: jiff::Timestamp = row.timestamp.parse().expect("a message has a time");
    assert!(now.duration_since(at).as_secs() < 120, "{at}");
    let mime = row.attachments[0].mime_type.as_deref();
    assert!(mime.is_some_and(|m| m.starts_with("audio/")), "{mime:?}");
    let view = &device.view;
    let followed: Vec<_> = view.threads.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(followed.len(), 2, "{followed:?}");
    let alone = view.dms.iter().find(|d| d.id.get() == groups[0]);
    assert!(alone.is_some_and(|d| d.peers.is_empty()), "{alone:?}");
    device.shutdown().await;
    let mut rarer = frames::rarer_frames(&t, general, voice).await;
    server.terminate().await;
    rarer[0].wait("server_restart").await;

    let mut shapes = Shapes::default();
    for c in [&owner, &alice, &bob, &second, &late, &resumed, &full]
        .into_iter()
        .chain(&rarer)
    {
        c.record(&mut shapes);
    }
    if std::env::var_os("OWNCORD_RECORD_SHAPES").is_some() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../owncord-testserver/fixtures/server-shapes.json"
        );
        std::fs::write(file, shapes.to_json()).unwrap();
    } else {
        // A key this build does not know yet is an addition, which the
        // protocol allows; anything else changes what the fake must send.
        let differences = shapes.differences(&Shapes::recorded());
        let (added, changed): (Vec<_>, Vec<_>) = differences
            .into_iter()
            .partition(|d| d.ends_with("unknown key") || d.ends_with("not recorded"));
        eprintln!("not in the recording: {added:#?}");
        assert_eq!(
            changed,
            Vec::<String>::new(),
            "the recording is out of date"
        );
    }
}
