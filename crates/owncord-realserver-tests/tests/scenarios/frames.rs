//! Frames and replies that ordinary use of an account does not cause:
//! server settings, admin changes, moderation, calls, alarms, assets. Called
//! by the recording scenario so their shapes are recorded too.

use std::sync::Arc;

use owncord_transport::Transport;
use serde_json::{Value, json};

use crate::harness::raw::RawClient;
use crate::harness::{PASSWORD, post};

/// A 1x1 PNG.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 248, 207, 192, 240, 31, 0,
    5, 0, 1, 255, 86, 199, 47, 13, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

/// Causes each of them and returns the clients that saw them.
pub async fn rarer_frames(t: &Arc<Transport>, general: i64, voice: i64) -> Vec<RawClient> {
    let mut owner = RawClient::connect(t, "owner").await;
    let mut alice = RawClient::connect(t, "alice").await;
    let me = alice.get("GET auth/me", "/api/v1/auth/me").await["id"]
        .as_i64()
        .unwrap();
    let bob_id = RawClient::connect(t, "bob")
        .await
        .get("GET auth/me", "/api/v1/auth/me")
        .await["id"]
        .as_i64()
        .unwrap();

    alice
        .send(
            "sidebar_pin",
            json!({"channel_id": general, "pinned": true}),
        )
        .await;
    alice.wait("sidebar_pin_ok").await;
    alice.wait("sidebar_pins_update").await;
    let mut seen = vec![refused(t).await, refused_epoch(t).await];
    // Before the block below, after which alice would have to accept bob
    // again to be called.
    seen.push(call_frames(t, (me, bob_id), &mut alice).await);

    // What the account page and the composer read and write.
    let privacy = "/api/v1/users/me/privacy";
    alice.get("GET privacy", privacy).await;
    let choice = json!({"allow_member_dms": true, "message_requests": true});
    alice.write("PUT privacy", "PUT", privacy, choice).await;
    let block = format!("/api/v1/blocks/{bob_id}");
    alice.write("PUT blocks", "PUT", &block, json!({})).await;
    alice.get("GET blocks", "/api/v1/blocks").await;
    alice
        .write("DELETE blocks", "DELETE", &block, json!({}))
        .await;
    alice
        .write(
            "PATCH users/me",
            "PATCH",
            "/api/v1/users/me",
            json!({"username": "alice", "display_name": "Alice", "about": "hello"}),
        )
        .await;
    alice.get("GET storage", "/api/v1/users/me/storage").await;

    // A banner and a published key, then an about that is cleared.
    alice
        .multipart("/api/v1/users/me/banner", &[], "b.png", "image/png", PNG)
        .await;
    for change in [
        json!({"username": "alice", "banner_color": "#336699", "identity_public_key": "b3du"}),
        json!({"username": "alice", "about": ""}),
        json!({"username": "alice", "about": "back"}),
    ] {
        alice
            .write("PATCH users/me", "PATCH", "/api/v1/users/me", change)
            .await;
    }

    // A picture, sent with a file id that no upload has.
    alice
        .send("channel_focus", json!({"channel_id": general}))
        .await;
    let picture = alice.upload("dot.png", "image/png", PNG).await;
    let unknown = "00000000-0000-4000-8000-000000000000";
    alice
        .say(general, "a dot", json!({"attachments": [picture, unknown]}))
        .await;
    alice.wait("chat_message").await;
    presence_frames(t, general, &mut owner, &mut alice).await;
    message_frames(general, &mut owner, &mut alice).await;
    seen.extend(moderation_frames(t, bob_id, &mut owner, &mut alice).await);
    moved_frames(voice, me, &mut owner, &mut alice).await;

    // A forum post, which has no starter message.
    let forum = json!({"name": "ideas", "type": "forum"});
    let forum = owner.admin("POST", "/admin/api/channels", forum).await;
    let settings = json!({
        "tags": [{"name": "Idea", "emoji": "💡"}, {"name": "Bug", "emoji": ""}],
        "require_tag": false,
        "default_auto_archive_minutes": 1440,
    });
    let path = format!("/admin/api/channels/{}/forum", forum["id"]);
    owner.admin("PUT", &path, settings).await;
    let tag = alice.wait("channel_update").await["forum"]["tags"][0]["id"].clone();
    // The post itself is announced to who has the forum open.
    alice
        .send("channel_focus", json!({"channel_id": forum["id"]}))
        .await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    alice
        .send(
            "forum_post_create",
            json!({
                "client_message_id": format!("{now}:00000000-0000-4000-8000-000000000002"),
                "channel_id": forum["id"],
                "name": "Dark mode",
                "content": "Please.",
                "attachments": [],
                "tag_ids": [tag],
            }),
        )
        .await;
    alice.wait("forum_post_create_ok").await;
    alice.wait("thread_follow_update").await;

    // A member who published a key comes back from a ban.
    let dave = RawClient::connect(t, "dave").await;
    let mut dave_id = RawClient::connect(t, "dave").await;
    let id = dave_id.get("GET auth/me", "/api/v1/auth/me").await["id"].clone();
    let key = json!({"username": "dave", "identity_public_key": "b3du"});
    dave.admin("PATCH", "/api/v1/users/me", key).await;
    for banned in [true, false] {
        let path = format!("/admin/api/users/{id}");
        owner.admin("PATCH", &path, json!({"banned": banned})).await;
    }
    alice.wait("member_join").await;

    // Custom emoji and stickers.
    owner
        .multipart(
            "/api/v1/emoji",
            &[("shortcode", "wave")],
            "wave.png",
            "image/png",
            PNG,
        )
        .await;
    alice.wait("emoji_update").await;
    owner
        .multipart(
            "/api/v1/stickers",
            &[("name", "wave")],
            "wave.png",
            "image/png",
            PNG,
        )
        .await;
    alice.wait("sticker_update").await;
    alice.get("GET emoji", "/api/v1/emoji").await;
    alice.get("GET stickers", "/api/v1/stickers").await;

    let category = json!({"name": "Rooms"});
    owner
        .admin("POST", "/admin/api/channels/categories", category)
        .await;
    owner.wait("channel_categories").await;

    // A role two members hold, then gone.
    let role = owner
        .admin("POST", "/admin/api/roles", json!({"name": "Crew"}))
        .await["id"]
        .as_i64()
        .unwrap();
    for id in [me, bob_id] {
        let path = format!("/admin/api/users/{id}/roles/{role}");
        owner.admin("PUT", &path, json!({})).await;
    }
    let path = format!("/admin/api/roles/{role}");
    owner.admin("DELETE", &path, json!({})).await;
    alice.wait("member_update_batch").await;

    // One save of every setting clients follow, then the limits below.
    let settings = json!({
        "game_activity_enabled": "false",
        "voice_max_video_kbps": "2000",
        "voice_video_fec_enabled": "false",
        "default_notification_level": "mentions",
        "voice_text_chat_enabled": "false",
        "voice_room_max_users": "2",
        "join_alarm_count": "2",
    });
    owner.admin("PATCH", "/admin/api/settings", settings).await;
    for kind in [
        "server_settings",
        "game_activity_policy",
        "video_bitrate_cap",
        "notification_default",
        "voice_text_chat",
    ] {
        alice.wait(kind).await;
    }
    let types = json!({"upload_blocked_extensions": "bat", "upload_allowed_extensions": "png"});
    owner.admin("PATCH", "/admin/api/settings", types).await;
    alice.wait("upload_policy").await;

    // A full room, and a client that reads the roster in one frame.
    owner.send("voice_join", json!({"channel_id": voice})).await;
    owner.wait("voice_token").await;
    let announce = json!({"public_key": "a2V5", "signature": "c2ln"});
    owner.send("voice_e2ee_announce", announce).await;
    owner.send("voice_watch", json!({"user_ids": [me]})).await;
    let mut roster = RawClient::connect_with(t, "bob", &["voice_roster"]).await;
    roster
        .send("voice_join", json!({"channel_id": voice}))
        .await;
    roster.wait("voice_roster").await;
    owner.wait("voice_room_warning").await;
    for c in [&mut roster, &mut owner] {
        c.send("voice_leave", json!({})).await;
    }

    // Two new accounts at once.
    let invite = json!({"max_uses": 2, "expires_in_hours": 1});
    let invite = owner.admin("POST", "/api/v1/invites", invite).await;
    for name in ["erin", "frank"] {
        let body = json!({"username": name, "password": PASSWORD, "invite_code": invite["code"]});
        post(t, "/api/v1/auth/register", &body, None).await;
    }
    owner.wait("join_alarm").await;

    // The full state of an account with all of the above.
    let again = RawClient::connect(t, "alice").await;

    seen.extend([owner, alice, roster, dave_id]);
    seen.insert(0, again);
    seen
}

/// A sign-in with a token nobody has.
async fn refused(t: &Arc<Transport>) -> RawClient {
    let epoch = owncord_proto::PROTOCOL_EPOCH;
    RawClient::refused(t, json!({"token": "nobody's", "epoch": epoch})).await
}

/// A sign-in by a client older than the server allows.
async fn refused_epoch(t: &Arc<Transport>) -> RawClient {
    RawClient::refused(t, json!({"token": "nobody's", "epoch": 1})).await
}

/// Typing, a status, a game, a song and somebody on a phone.
async fn presence_frames(
    t: &Arc<Transport>,
    general: i64,
    owner: &mut RawClient,
    alice: &mut RawClient,
) {
    let typing = json!({"channel_id": general});
    owner.send("typing_start", typing).await;
    alice.wait("typing").await;
    let status = json!({"status": "dnd", "custom_status": "in a meeting"});
    owner.send("presence_update", status).await;
    alice.wait("presence").await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let now = i64::try_from(now).unwrap();
    let game = json!({"activity": {"name": "Factorio", "started_at": now}});
    alice.send("activity_update", game).await;
    owner.wait("presence").await;
    let song = json!({"listening": {
        "title": "Song", "artist": "Band", "player": "Player",
        "started_at": now, "duration_ms": 215_000,
    }});
    alice.send("listening_update", song).await;
    owner.wait("presence").await;
    // Connecting is told to everyone in one batch.
    let mut phone = RawClient::connect_with(t, "dave", &["mobile"]).await;
    batch(owner, |u| u["mobile"] == true).await;
    let status = json!({"status": "online", "custom_status": ""});
    phone.send("presence_update", status).await;
    owner.wait("presence").await;
    // Told again when a second device connects.
    let _second = RawClient::connect(t, "owner").await;
    batch(owner, |u| u["custom_status"].is_string()).await;
}

/// Waits for a `presence_batch` with such an entry.
async fn batch(client: &mut RawClient, is: impl Fn(&Value) -> bool) {
    while !(client.wait("presence_batch").await["updates"].as_array())
        .is_some_and(|updates| updates.iter().any(&is))
    {}
}

/// A poll from its question to its end, a message forwarded, and messages
/// deleted together.
async fn message_frames(general: i64, owner: &mut RawClient, alice: &mut RawClient) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let poll = json!({
        "client_message_id": format!("{now}:00000000-0000-4000-8000-000000000003"),
        "channel_id": general,
        "question": "Lunch?",
        "answers": [{"text": "Pizza"}, {"text": "Sushi", "emoji": "🍣"}],
        "duration_hours": 1,
        "allow_multiselect": false,
    });
    owner.send("poll_create", poll).await;
    let poll = owner.wait("poll_create_ok").await["message_id"].clone();
    let vote = json!({"message_id": poll, "answer_ids": [2]});
    alice.send("poll_vote", vote).await;
    alice.wait("poll_vote_ok").await;
    let messages = format!("/api/v1/channels/{general}/messages?limit=50");
    alice.get("GET messages", &messages).await;
    owner.send("poll_end", json!({"message_id": poll})).await;
    owner.wait("poll_end_ok").await;
    alice.wait("poll_update").await;

    let said = owner.say(general, "read this", json!({})).await;
    let forward = json!({
        "client_message_id": format!("{now}:00000000-0000-4000-8000-000000000004"),
        "channel_id": general,
        "message_id": said,
    });
    owner.send("chat_forward", forward).await;
    owner.wait("chat_forward_ok").await;
    alice.get("GET messages", &messages).await;
    let purge = format!("/api/v1/channels/{general}/messages/purge");
    owner.admin("POST", &purge, json!({"limit": 2})).await;
    alice.wait("chat_bulk_deleted").await;
}

/// A report, a warning and a timeout with an appeal, to the member and to
/// the moderator.
async fn moderation_frames(
    t: &Arc<Transport>,
    bob_id: i64,
    owner: &mut RawClient,
    alice: &mut RawClient,
) -> [RawClient; 2] {
    let mut bob = RawClient::connect(t, "bob").await;
    let report = json!({
        "target_type": "user", "target_id": bob_id.to_string(),
        "reason": "spam", "detail": "",
    });
    alice.admin("POST", "/api/v1/reports/", report).await;
    owner.wait("mod_queue").await;

    let on_bob = |what: &str| format!("/api/v1/moderation/users/{bob_id}/{what}");
    let warning = json!({"reason": "Be kind."});
    owner.admin("POST", &on_bob("warn"), warning).await;
    let warning = bob.wait("mod_action").await["id"].clone();
    let timeout = json!({"reason": "Calm down.", "duration_seconds": 600});
    owner.admin("POST", &on_bob("timeout"), timeout).await;
    for c in [&mut *owner, &mut bob] {
        c.wait("member_timeouts").await;
    }
    // The full state of a member warned and timed out.
    let sanctioned = RawClient::connect(t, "bob").await;

    let appeal = json!({"action_id": warning, "body": "I was."});
    bob.admin("POST", "/api/v1/appeals/", appeal).await;
    let appeal = loop {
        let change = owner.wait("mod_queue").await;
        if let Some(id) = change["appeal_id"].as_str() {
            break id.to_owned();
        }
    };
    let appeal = |what: &str| format!("/api/v1/moderation/appeals/{appeal}/{what}");
    owner.admin("POST", &appeal("assign"), json!({})).await;
    bob.wait("appeal_status").await;
    let decision = json!({"outcome": "overturned", "note": "Right."});
    owner.admin("POST", &appeal("decide"), decision).await;
    bob.wait("appeal_status").await;
    owner.admin("POST", &on_bob("untimeout"), json!({})).await;
    bob.wait("member_timeouts").await;
    [bob, sanctioned]
}

/// A DM call that rings, is declined, and has two people in it.
async fn call_frames(
    t: &Arc<Transport>,
    (alice_id, bob_id): (i64, i64),
    alice: &mut RawClient,
) -> RawClient {
    let mut bob = RawClient::connect(t, "bob").await;
    let dm = json!({"recipient_id": bob_id});
    let dm = alice.admin("POST", "/api/v1/dms", dm).await["channel_id"].clone();
    let dm = json!({"channel_id": dm});
    alice.send("voice_join", dm.clone()).await;
    alice.wait("voice_token").await;
    alice.send("call_ring", dm.clone()).await;
    bob.wait("call_incoming").await;
    bob.send("call_decline", dm.clone()).await;
    alice.wait("call_declined").await;

    bob.send("voice_join", dm).await;
    bob.wait("voice_token").await;
    for announce in [
        json!({"public_key": "a2V5", "signature": "c2ln"}),
        json!({
            "public_key": "a2V5", "signature": "c2ln", "identity_public_key": "b3du",
            "video_decode": ["vp8"], "key_slots": true, "bound_offers": true,
        }),
    ] {
        bob.send("voice_e2ee_announce", announce).await;
        alice.wait("voice_e2ee_announce").await;
    }
    // The lowest user id in the call hands out the key.
    let offer = json!({"target_user_id": bob_id, "encrypted_key": "a2V5", "iv": "aXY="});
    alice.send("voice_e2ee_offer", offer).await;
    bob.wait("voice_e2ee_offer").await;
    for watch in [
        json!({"user_ids": [alice_id]}),
        json!({"user_ids": [alice_id], "music_id": alice_id}),
    ] {
        bob.send("voice_watch", watch).await;
        alice.wait("voice_watching").await;
    }
    for speaking in [json!(true), json!(null)] {
        bob.send("voice_speak", json!({"speaking": speaking})).await;
        alice.wait("voice_speaking").await;
    }
    for c in [&mut bob, alice] {
        c.send("voice_leave", json!({})).await;
    }
    bob
}

/// Moved by a moderator, and moved into a room of one's own; the channel is
/// deleted afterwards.
async fn moved_frames(voice: i64, alice_id: i64, owner: &mut RawClient, alice: &mut RawClient) {
    let lounge = json!({"name": "Lounge", "type": "voice"});
    let lounge = owner.admin("POST", "/admin/api/channels", lounge).await["id"].clone();
    alice.send("voice_join", json!({"channel_id": voice})).await;
    alice.wait("voice_token").await;
    let to_lounge = json!({"user_id": alice_id, "to_channel_id": lounge});
    owner.send("voice_mod_move", to_lounge).await;
    alice.wait("voice_moved").await;
    let path = format!("/admin/api/channels/{lounge}");
    let hub = format!("{path}/join-to-create");
    owner.admin("PUT", &hub, json!({"enabled": true})).await;
    alice
        .send("voice_join", json!({"channel_id": lounge}))
        .await;
    alice.wait("voice_moved").await;
    owner.admin("DELETE", &path, json!({})).await;
    alice.wait("channel_delete").await;
}
