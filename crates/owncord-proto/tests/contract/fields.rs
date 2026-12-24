//! Every field a payload reads fails to decode with another JSON type, and a
//! required one when it is missing.

use super::fixtures::{Frame, fixtures};
use super::server_frames::decoder;
use owncord_proto::ServerMsgType;
use serde_json::{Map, Value, json};

/// Fields each modelled payload reads: (JSON pointer to the object, key,
/// required). Required means a missing key must fail decoding; every listed
/// key must fail decoding when its JSON type is flipped (section 5.2).
/// (key, required) pairs of one object.
type Keys = &'static [(&'static str, bool)];

const FIELDS: &[(&str, &str, Keys)] = &[
    (
        "dm_channel_open",
        "",
        &[
            ("channel_id", true),
            ("name", false),
            ("is_group", false),
            ("recipient", false),
            ("recipients", false),
            ("owner_id", false),
            ("icon", false),
            ("last_message_id", true),
            ("last_message", true),
            ("last_message_at", true),
            ("unread_count", true),
            ("mention_count", false),
            ("last_read_message_id", false),
        ],
    ),
    (
        "dm_channel_open",
        "/recipients/0",
        &[
            ("id", true),
            ("username", true),
            ("display_name", false),
            ("avatar", false),
            ("status", false),
        ],
    ),
    ("dm_channel_close", "", &[("channel_id", true)]),
    (
        "dm_request",
        "",
        &[
            ("id", true),
            ("state", true),
            ("channel_id", true),
            ("sender", true),
            ("preview", false),
            ("created_at", false),
            ("decided_at", false),
        ],
    ),
    (
        "dm_request",
        "/sender",
        &[
            ("id", true),
            ("username", true),
            ("display_name", false),
            ("avatar", false),
        ],
    ),
    (
        "dm_request",
        "/preview",
        &[
            ("message_id", false),
            ("content", false),
            ("timestamp", false),
        ],
    ),
    (
        "auth_ok",
        "",
        &[
            ("user", true),
            ("server_name", true),
            ("motd", false),
            ("replay_source", true),
            ("upload_policy", false),
            ("game_activity_policy", false),
            ("video_bitrate_cap", false),
            ("notification_default", false),
            ("voice_text_chat", false),
            ("server_settings", false),
        ],
    ),
    (
        "auth_ok",
        "/user",
        &[
            ("id", true),
            ("username", true),
            ("display_name", false),
            ("avatar", false),
            ("role", false),
            ("role_ids", false),
            ("status", false),
        ],
    ),
    (
        "auth_error",
        "",
        &[
            ("message", true),
            ("code", false),
            ("client_epoch", false),
            ("server_epoch", false),
            ("min_epoch", false),
        ],
    ),
    (
        "ready",
        "",
        &[
            ("capabilities", true),
            ("channels", true),
            ("categories", false),
            ("voice_states", false),
            ("voice_channel_sessions", false),
            ("server_time_ms", false),
            ("server_name", false),
            ("motd", false),
            ("dm_channels", false),
            ("sidebar_pins", false),
            ("threads", false),
        ],
    ),
    (
        "ready",
        "/sidebar_pins",
        &[("channel_ids", true), ("rev", true)],
    ),
    (
        "ready",
        "/channels/0",
        &[
            ("id", true),
            ("name", true),
            ("type", true),
            ("category", false),
            ("category_id", false),
            ("category_position", false),
            ("position", true),
            ("topic", false),
            ("can_send", false),
            ("can_attach", false),
            ("can_delete_others", false),
            ("can_pin", false),
            ("can_react", false),
            ("can_moderate_voice", false),
            ("can_move_voice", false),
            ("voice_max_users", false),
            ("afk", false),
            ("unread_count", false),
            ("mention_count", false),
            ("last_message_id", false),
            ("last_read_message_id", false),
            ("nsfw", false),
            ("private", false),
            ("nsfw_acknowledged", false),
        ],
    ),
    (
        "nsfw_ack",
        "",
        &[("channel_id", true), ("acknowledged", true)],
    ),
    (
        "upload_policy",
        "",
        &[("blocked_extensions", true), ("allowed_extensions", true)],
    ),
    ("emoji_update", "", &[("emoji", true)]),
    (
        "poll_update",
        "",
        &[
            ("channel_id", true),
            ("message_id", true),
            ("version", true),
            ("total_voters", true),
            ("counts", true),
            ("ended", true),
            ("ended_at", false),
            ("user_id", false),
            ("answer_ids", false),
        ],
    ),
    (
        "poll_update",
        "/counts/0",
        &[("answer_id", true), ("count", true)],
    ),
    (
        "poll_vote_ok",
        "",
        &[
            ("message_id", true),
            ("version", true),
            ("answer_ids", true),
        ],
    ),
    (
        "forum_post_create_ok",
        "",
        &[
            ("message_id", true),
            ("thread", false),
            // Not `client_message_id`: a value it cannot read counts as none.
            ("skipped_attachment_ids", false),
        ],
    ),
    (
        "forum_post_create_ok",
        "/thread/post/first_message",
        &[
            ("id", true),
            ("author_id", false),
            ("preview", false),
            ("deleted", false),
            ("has_attachments", false),
        ],
    ),
    (
        "chat_forward_ok",
        "",
        &[
            ("message_id", true),
            ("channel_id", true),
            ("client_message_id", true),
            ("deduplicated", false),
        ],
    ),
    (
        "poll_create_ok",
        "",
        &[
            ("message_id", true),
            ("channel_id", true),
            ("client_message_id", true),
            ("deduplicated", false),
        ],
    ),
    ("poll_end_ok", "", &[("message_id", true)]),
    (
        "mod_queue",
        "",
        &[("report_id", false), ("appeal_id", false), ("state", true)],
    ),
    (
        "mod_action",
        "",
        &[
            ("id", true),
            ("kind", true),
            ("reason", false),
            ("expires_at", false),
        ],
    ),
    (
        "appeal_status",
        "",
        &[("id", true), ("state", true), ("decision_note", false)],
    ),
    (
        "emoji_update",
        "/emoji/0",
        &[("id", true), ("shortcode", true), ("url", true)],
    ),
    (
        "chat_message",
        "",
        &[
            ("id", true),
            ("channel_id", true),
            ("user", true),
            ("content", true),
            ("reply_to", false),
            ("timestamp", true),
            ("edited_at", false),
            ("attachments", false),
            ("pinned", false),
            ("mentions", false),
            ("mention_roles", false),
            ("mentions_everyone", false),
            ("mentions_here", false),
            ("client_message_id", false),
            ("kind", false),
            ("reactions", false),
            ("referenced_message", false),
            ("thread", false),
        ],
    ),
    (
        "chat_message",
        "/reactions/0",
        &[("emoji", true), ("count", true), ("me", false)],
    ),
    (
        "chat_message",
        "/user",
        &[
            ("id", true),
            ("username", true),
            ("display_name", false),
            ("avatar", false),
            ("role", false),
        ],
    ),
    (
        "chat_send_ok",
        "",
        &[
            ("message_id", true),
            ("timestamp", true),
            ("client_message_id", false),
            ("deduplicated", false),
            ("skipped_attachment_ids", false),
        ],
    ),
    (
        "error",
        "",
        &[
            ("code", true),
            ("message", true),
            ("retry_after_ms", false),
            ("thread_id", false),
        ],
    ),
    (
        "ready",
        "/members/0",
        &[
            ("id", true),
            ("username", true),
            ("avatar", false),
            ("role", false),
            ("role_ids", false),
            ("status", false),
            ("display_name", false),
            ("about", false),
            ("created_at", false),
            ("custom_status", false),
            ("mobile", false),
            ("identity_public_key", false),
            ("banner", false),
            ("banner_color", false),
        ],
    ),
    (
        "ready",
        "/roles/0",
        &[
            ("id", true),
            ("name", false),
            ("color", false),
            ("permissions", false),
            ("position", false),
            ("is_default", false),
            ("hoist", false),
            ("mentionable", false),
        ],
    ),
    (
        "ready",
        "",
        &[
            ("members", false),
            ("roles", false),
            ("member_timeouts", false),
            ("activities", false),
            ("listening", false),
        ],
    ),
    ("member_join", "", &[("user", true), ("status", false)]),
    (
        "member_join",
        "/user",
        &[
            ("id", true),
            ("username", true),
            ("avatar", false),
            ("role", false),
            ("role_ids", false),
            ("display_name", false),
            ("about", false),
            ("created_at", false),
            ("identity_public_key", false),
        ],
    ),
    (
        "member_update",
        "",
        &[("user_id", true), ("role", true), ("role_ids", true)],
    ),
    (
        "user_update",
        "",
        &[
            ("user_id", true),
            ("username", true),
            ("avatar", false),
            ("display_name", false),
            ("about", false),
            ("banner", false),
            ("banner_color", false),
            ("identity_public_key", false),
        ],
    ),
    ("member_ban", "", &[("user_id", true)]),
    ("roles_update", "", &[("roles", true)]),
    (
        "roles_update",
        "/roles/0",
        &[
            ("id", true),
            ("name", false),
            ("color", false),
            ("permissions", false),
            ("position", false),
            ("is_default", false),
            ("hoist", false),
            ("mentionable", false),
        ],
    ),
    ("member_timeouts", "", &[("timeouts", true)]),
    (
        "member_timeouts",
        "/timeouts/0",
        &[("user_id", true), ("expires_at", true)],
    ),
    (
        "presence",
        "",
        &[
            ("user_id", true),
            ("status", true),
            ("custom_status", false),
            ("activity", false),
            ("listening", false),
            ("mobile", false),
        ],
    ),
    ("presence_batch", "", &[("updates", true), ("full", false)]),
    (
        "presence_batch",
        "/updates/0",
        &[
            ("user_id", true),
            ("status", true),
            ("custom_status", false),
            ("activity", false),
            ("listening", false),
        ],
    ),
    ("typing", "", &[("channel_id", true), ("user_id", true)]),
    (
        "read_state",
        "",
        &[
            ("channel_id", true),
            ("last_read_message_id", true),
            ("unread_count", true),
            ("mention_count", true),
        ],
    ),
    (
        "mention_count",
        "",
        &[("channel_id", true), ("count", true)],
    ),
    ("channel_activity", "", &[("channels", true)]),
    (
        "channel_activity",
        "/channels/0",
        &[
            ("channel_id", true),
            ("message_id", true),
            ("author_id", false),
            ("mentions_you", true),
            ("mentions_everyone", true),
        ],
    ),
    (
        "chat_pinned",
        "",
        &[("message_id", true), ("channel_id", true), ("pinned", true)],
    ),
    (
        "chat_bulk_deleted",
        "",
        &[("channel_id", true), ("ids", true)],
    ),
    (
        "reaction_update",
        "",
        &[
            ("message_id", true),
            ("channel_id", true),
            ("emoji", true),
            ("user_id", true),
            ("action", true),
        ],
    ),
    (
        "server_restart",
        "",
        &[
            ("reason", true),
            ("delay_seconds", true),
            ("reconnect_spread_ms", false),
        ],
    ),
    (
        "call_declined",
        "",
        &[("channel_id", true), ("from_user", true)],
    ),
    (
        "call_incoming",
        "",
        &[
            ("channel_id", true),
            ("from_user", true),
            ("username", false),
        ],
    ),
    (
        "channel_create",
        "",
        &[
            ("id", true),
            ("name", true),
            ("position", true),
            ("type", true),
            ("afk", false),
            ("can_attach", false),
            ("can_bypass_slow_mode", false),
            ("can_delete_others", false),
            ("can_moderate_voice", false),
            ("can_move_voice", false),
            ("can_pin", false),
            ("can_react", false),
            ("can_send", false),
            ("category", false),
            ("category_id", false),
            ("category_position", false),
            ("nsfw", false),
            ("private", false),
            ("slow_mode", false),
            ("topic", false),
            ("voice_max_users", false),
        ],
    ),
    ("channel_delete", "", &[("id", true)]),
    (
        "channel_update",
        "",
        &[
            ("id", true),
            ("name", true),
            ("position", true),
            ("type", true),
            ("afk", false),
            ("category", false),
            ("category_id", false),
            ("category_position", false),
            ("nsfw", false),
            ("private", false),
            ("slow_mode", false),
            ("topic", false),
            ("voice_max_users", false),
        ],
    ),
    (
        "chat_deleted",
        "",
        &[("channel_id", true), ("message_id", true)],
    ),
    (
        "chat_edited",
        "",
        &[
            ("channel_id", true),
            ("content", true),
            ("message_id", true),
            ("edited_at", false),
            ("mention_roles", false),
            ("mentions", false),
            ("mentions_everyone", false),
            ("mentions_here", false),
        ],
    ),
    (
        "voice_channel_session",
        "",
        &[
            ("channel_id", true),
            ("rev", false),
            ("started_at_ms", false),
            ("status", false),
            ("status_by", false),
        ],
    ),
    (
        "voice_config",
        "",
        &[("bitrate", true), ("channel_id", true), ("quality", false)],
    ),
    (
        "voice_disconnected",
        "",
        &[("channel_id", false), ("reason", false)],
    ),
    (
        "voice_e2ee_announce",
        "",
        &[("public_key", true), ("signature", true), ("user_id", true)],
    ),
    (
        "voice_e2ee_offer",
        "",
        &[
            ("encrypted_key", true),
            ("from_user_id", true),
            ("iv", true),
        ],
    ),
    (
        "voice_leave",
        "",
        &[("channel_id", true), ("user_id", true)],
    ),
    (
        "voice_moved",
        "",
        &[("to_channel_id", true), ("by_user_id", false)],
    ),
    (
        "voice_speaking",
        "",
        &[("user_id", true), ("speaking", false)],
    ),
    (
        "voice_watching",
        "",
        &[("user_id", true), ("user_ids", false), ("music_id", false)],
    ),
    (
        "voice_state",
        "",
        &[
            ("channel_id", true),
            ("user_id", true),
            ("camera", false),
            ("deafened", false),
            ("muted", false),
            ("screenshare", false),
            ("server_deafened", false),
            ("server_muted", false),
        ],
    ),
    (
        "voice_token",
        "",
        &[
            ("channel_id", true),
            ("token", true),
            ("url", true),
            ("direct_url", false),
            ("is_key_holder", false),
        ],
    ),
];

/// A value of a different JSON type that no field type accepts.
fn flipped(v: &Value) -> Value {
    match v {
        Value::Number(_) => json!("flipped"),
        Value::String(_) | Value::Bool(_) | Value::Array(_) | Value::Object(_) => json!(1.5),
        Value::Null => json!({ "flipped": true }),
    }
}

/// Modelled types with nothing to flip.
const NO_FIELDS: &[&str] = &["pong"];

/// Modelled types for which the server records no frame at the pinned
/// commit; their shapes are checked by the payloads' own tests.
const NO_SAMPLE: &[&str] = &[
    "channel_categories",
    "command_reply",
    "game_activity_policy",
    "join_alarm",
    "member_update_batch",
    "message_link_previews",
    "notification_default",
    "plugin_broadcast",
    "server_settings",
    "sidebar_pin_ok",
    "sidebar_pins_update",
    "sticker_update",
    "thread_changed",
    "thread_create_ok",
    "thread_deleted",
    "thread_follow_ok",
    "thread_follow_update",
    "thread_update_ok",
    "video_bitrate_cap",
    "voice_room_warning",
    "voice_roster",
    "voice_text_chat",
];

#[test]
fn every_modelled_type_has_its_fields_checked() {
    let frames = fixtures();
    for t in ServerMsgType::ALL {
        let kind = t.as_str();
        if decoder(kind).is_none() {
            continue;
        }
        let listed = [
            FIELDS.iter().any(|(k, ..)| *k == kind),
            NO_FIELDS.contains(&kind),
            NO_SAMPLE.contains(&kind),
        ];
        assert_eq!(
            listed.iter().filter(|l| **l).count(),
            1,
            "{kind}: list its fields in FIELDS, or say why not"
        );
        if NO_SAMPLE.contains(&kind) {
            assert!(
                !frames.iter().any(|f| f.frame["type"] == kind),
                "{kind} has a fixture now: list its fields"
            );
        }
    }
}

fn object_at<'a>(payload: &'a mut Value, pointer: &str) -> Option<&'a mut Map<String, Value>> {
    payload.pointer_mut(pointer)?.as_object_mut()
}

#[test]
fn type_flips_and_missing_required_fields_fail() {
    let mut frames = fixtures();
    // No recorded message carries a reaction: one that does.
    let mut reacted = frames
        .iter()
        .find(|f| f.dir == "s2c" && f.frame["type"] == "chat_message")
        .map(|f| f.frame.clone())
        .unwrap();
    reacted["payload"]["reactions"] = json!([{"emoji": "a", "count": 1, "me": false}]);
    frames.push(Frame {
        journey: "reacted".to_owned(),
        dir: "s2c".to_owned(),
        frame: reacted,
    });
    let mut checked = 0_usize;
    for (kind, pointer, fields) in FIELDS {
        let decode = decoder(kind).unwrap();
        let samples: Vec<&Frame> = frames
            .iter()
            .filter(|f| f.dir == "s2c" && f.frame["type"] == *kind)
            .collect();
        assert!(!samples.is_empty(), "no fixture for {kind}");
        assert!(
            samples.iter().any(|f| f.frame["payload"]
                .pointer(pointer)
                .is_some_and(Value::is_object)),
            "{kind}{pointer} is in no sample"
        );
        for sample in samples {
            if !sample.frame["payload"]
                .pointer(pointer)
                .is_some_and(Value::is_object)
            {
                continue;
            }
            for (key, required) in *fields {
                // Remove the key.
                let mut frame = sample.frame.clone();
                let obj = object_at(frame.get_mut("payload").unwrap(), pointer).unwrap();
                let present = obj.remove(*key);
                let result = decode(&frame);
                if *required {
                    assert!(
                        result.is_err(),
                        "{}: {kind}{pointer}.{key} is required but missing decoded",
                        sample.journey
                    );
                } else {
                    assert!(
                        result.is_ok(),
                        "{}: {kind}{pointer}.{key} is optional but missing failed: {result:?}",
                        sample.journey
                    );
                }
                // Flip its type, when the fixture carries it.
                if let Some(value) = present {
                    let mut frame = sample.frame.clone();
                    let obj = object_at(frame.get_mut("payload").unwrap(), pointer).unwrap();
                    obj.insert((*key).to_string(), flipped(&value));
                    assert!(
                        decode(&frame).is_err(),
                        "{}: {kind}{pointer}.{key} accepted a flipped type",
                        sample.journey
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 100, "only {checked} flips checked");
}
