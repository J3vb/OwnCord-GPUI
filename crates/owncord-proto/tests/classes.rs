//! Which server frames carry `seq`, and so come back on a resume. Copied from
//! the "Server -> Client" table of OwnCord's `docs/protocol.md` at the pinned
//! commit (`voice_channel_session` is not in that table; it is sent the same
//! way as `voice_state`). A type the client does not replay has to be read
//! again after a resume, so a new type must be put in one of the two lists.

use owncord_proto::ServerMsgType;

/// Sequenced and replayed. A full `presence_batch` snapshot and the copy of
/// `thread_deleted` to an open thread go out without `seq`.
const SEQUENCED: &[&str] = &[
    "chat_message",
    "thread_changed",
    "thread_deleted",
    "chat_edited",
    "chat_deleted",
    "chat_pinned",
    "chat_bulk_deleted",
    "reaction_update",
    "poll_update",
    "message_link_previews",
    "presence",
    "presence_batch",
    "channel_update",
    "channel_delete",
    "voice_state",
    "voice_leave",
    "voice_channel_session",
    "member_join",
    "member_update",
    "member_update_batch",
    "user_update",
    "member_ban",
    "roles_update",
    "emoji_update",
    "sticker_update",
    "server_restart",
    "plugin_broadcast",
];

/// Sent once, to whoever is connected then.
const UNSEQUENCED: &[&str] = &[
    "auth_ok",
    "auth_error",
    "ready",
    "chat_send_ok",
    "chat_forward_ok",
    "poll_create_ok",
    "poll_vote_ok",
    "poll_end_ok",
    "thread_create_ok",
    "thread_update_ok",
    "thread_follow_ok",
    "sidebar_pin_ok",
    "sidebar_pins_update",
    "thread_follow_update",
    "forum_post_create_ok",
    "typing",
    "channel_create",
    "voice_config",
    "voice_token",
    "voice_moved",
    "voice_disconnected",
    "upload_policy",
    "game_activity_policy",
    "video_bitrate_cap",
    "voice_room_warning",
    "notification_default",
    "voice_text_chat",
    "server_settings",
    "join_alarm",
    "mod_queue",
    "mod_action",
    "member_timeouts",
    "channel_categories",
    "appeal_status",
    "mention_count",
    "read_state",
    "channel_activity",
    "error",
    "pong",
    "dm_channel_open",
    "dm_channel_close",
    "dm_request",
    "call_incoming",
    "call_declined",
    "voice_watching",
    "voice_roster",
    "voice_speaking",
    "voice_e2ee_announce",
    "voice_e2ee_offer",
    "command_reply",
    "nsfw_ack",
];

#[test]
fn every_server_type_has_a_delivery_class() {
    let types: Vec<&str> = ServerMsgType::ALL.iter().map(|t| t.as_str()).collect();
    for kind in &types {
        let classes =
            usize::from(SEQUENCED.contains(kind)) + usize::from(UNSEQUENCED.contains(kind));
        assert_eq!(classes, 1, "{kind} needs exactly one delivery class");
    }
    for kind in SEQUENCED.iter().chain(UNSEQUENCED) {
        assert!(types.contains(kind), "{kind} is not a server type");
    }
}
