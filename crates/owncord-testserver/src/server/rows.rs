//! The rows the fake sends, with every key the real server writes. Their
//! shapes are checked against a recording of it (`tests/shapes.rs`).

use serde_json::{Value, json};

/// When every fake message was written: as the database holds a time, which
/// is how the server sends it.
pub(super) const WRITTEN: &str = "2026-12-16 00:00:00";
/// When an edited one was edited.
pub(super) const EDITED: &str = "2026-12-16 00:01:00";
/// The time of groups, threads and requests.
pub(super) const LATER: &str = "2026-12-19 10:00:00";
/// The time a request was decided.
pub(super) const DECIDED: &str = "2026-12-19 11:00:00";

/// A `chat_message` payload.
pub(super) fn message(id: i64, channel: i64, author: i64, name: &str, content: &str) -> Value {
    json!({
        "id": id, "channel_id": channel,
        "user": {"id": author, "username": name, "role": "member", "avatar": null},
        "content": content, "timestamp": WRITTEN,
        "reply_to": null, "referenced_message": null,
        "attachments": [], "reactions": [], "pinned": false,
        "mentions": [], "mention_roles": [],
        "mentions_everyone": false, "mentions_here": false
    })
}

/// A stored message as the REST routes write it.
pub(super) fn as_history(mut m: Value) -> Value {
    if let Some(o) = m.as_object_mut() {
        for key in ["mentions_here", "client_message_id"] {
            o.remove(key);
        }
        for (key, default) in [("edited_at", Value::Null), ("deleted", json!(false))] {
            o.entry(key).or_insert(default);
        }
    }
    m["user"] = author(&m["user"]);
    m
}

/// The author as history and search write it.
pub(super) fn author(user: &Value) -> Value {
    json!({"id": user["id"], "username": user["username"]})
}

/// A user in a DM summary.
pub(super) fn dm_user(id: i64) -> Value {
    json!({"id": id, "username": format!("user{id}"), "display_name": "",
        "avatar": "", "status": "online"})
}

/// The `recipient` of a group nobody else is in: the server writes its
/// empty user, never `null`.
pub(super) fn nobody() -> Value {
    json!({"id": 0, "username": "", "display_name": "", "avatar": "", "status": ""})
}

/// A new thread.
pub(super) fn thread(id: i64, parent: i64, starter: i64, owner: i64, name: &str) -> Value {
    json!({
        "id": id, "parent_id": parent, "name": name, "owner_id": owner,
        "starter_message_id": starter, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": 0,
        "last_message_at": null, "created_at": LATER
    })
}

/// A followed thread in `ready`: the thread, without a forum post's data,
/// and the viewer's counters.
pub(super) fn followed(thread: &Value) -> Value {
    let mut thread = thread.clone();
    if let Some(t) = thread.as_object_mut() {
        t.remove("post");
    }
    json!({
        "thread": thread, "last_message_id": 0, "last_read_message_id": 0,
        "unread_count": 0, "mention_count": 0
    })
}

/// A channel in `ready`, everything allowed.
pub(super) fn channel(id: i64, name: &str, kind: &str, position: i64) -> Value {
    json!({
        "id": id, "name": name, "type": kind, "position": position,
        "category": "", "category_id": 0, "category_position": 0, "topic": "",
        "can_send": true, "can_attach": true, "can_react": true, "can_pin": true,
        "can_delete_others": true, "can_bypass_slow_mode": true,
        "can_moderate_voice": true, "can_move_voice": true,
        "slow_mode": 0, "nsfw": false, "nsfw_acknowledged": false,
        "afk": false, "private": false, "password_protected": false,
        "join_to_create": false, "temp_room": false, "temp_owner_id": 0,
        "voice_max_users": 0, "voice_max_video": 0,
        "unread_count": 0, "mention_count": 0,
        "last_message_id": 0, "last_read_message_id": 0
    })
}

/// A voice state.
pub(super) fn voice_state(channel: i64, user: i64, name: &str) -> Value {
    json!({
        "channel_id": channel, "user_id": user, "username": name,
        "muted": false, "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false
    })
}

/// A voice state as `ready` lists it.
pub(super) fn listed_voice_state(mut v: Value) -> Value {
    v["ServerMutedBy"] = Value::Null;
    v
}

/// The signed-in user in `auth_ok`.
pub(super) fn member(id: i64, name: &str) -> Value {
    json!({
        "id": id, "username": name, "display_name": null, "avatar": null,
        "role": "member", "role_ids": [4], "status": "online", "about": null,
        "banner": null, "banner_color": null, "custom_status": null,
        "custom_status_expires_at": null
    })
}

/// An `auth_ok` payload.
pub(super) fn auth_ok(user: &Value, replay_source: &str) -> Value {
    json!({
        "user": user, "server_name": "fake", "motd": "", "replay_source": replay_source,
        "game_activity_policy": {"enabled": false},
        "notification_default": {"level": "all"},
        "server_settings": {
            "default_notification_level": "all", "game_activity_enabled": false,
            "voice_max_video_kbps": 0, "voice_text_chat_enabled": true,
            "voice_video_fec_enabled": false
        },
        "upload_policy": {
            "blocked_extensions": [], "max_upload_bytes": 104_857_600,
            "staged_lifetime_seconds": 3600, "thumbnails": true
        },
        "video_bitrate_cap": {"max_video_bitrate": 0},
        "voice_text_chat": {"enabled": true}
    })
}

/// A `ready` payload with every list empty.
pub(super) fn ready() -> Value {
    json!({
        "capabilities": {
            "message_retry_window_seconds": 86400, "message_retry_floor_ms": 0,
            "forums": true, "game_activity": true, "link_previews": true,
            "listening_activity": true, "sidebar_pins": true, "threads": true,
            "thread_follows": true
        },
        "server_name": "fake", "motd": "", "server_time_ms": 1_794_657_600_000_u64,
        "activities": [], "channels": [], "dm_channels": [], "listening": [],
        "member_timeouts": [], "members": [], "notices": [], "roles": [],
        "sidebar_pins": {"channel_ids": [], "rev": 0}, "threads": [],
        "voice_channel_sessions": [], "voice_states": []
    })
}

/// A DM summary as `ready` and `GET /dms` list it: only there with the
/// viewer's read pointer.
pub(super) fn listed_dm(mut summary: Value) -> Value {
    summary["last_read_message_id"] = json!(0);
    summary
}
