//! Frames and replies that ordinary use of an account does not cause:
//! server settings, admin changes, alarms, assets. Called by the recording
//! scenario so their shapes are recorded too.

use std::sync::Arc;

use owncord_transport::Transport;
use serde_json::json;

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

    vec![owner, alice, roster, dave_id, again]
}
