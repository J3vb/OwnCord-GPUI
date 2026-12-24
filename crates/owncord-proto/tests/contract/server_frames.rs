//! Server to client: every modelled type decodes every frame recorded for it,
//! and the coverage baseline only shrinks.

use super::fixtures::{decode_as, fixtures};
use owncord_proto::payloads::{
    AppealStatus, AuthError, AuthOk, CallDeclined, CallIncoming, ChannelActivity,
    ChannelCategories, ChannelCreate, ChannelDelete, ChannelUpdate, ChatBulkDeleted, ChatDeleted,
    ChatEdited, ChatForwardOk, ChatMessage, ChatPinned, ChatSendOk, CommandReply, DmChannelClose,
    DmChannelOpen, DmRequest, EmojiUpdate, ErrorFrame, ForumPostCreateOk, GameActivityPolicy,
    JoinAlarm, MemberBan, MemberJoin, MemberTimeouts, MemberUpdate, MemberUpdateBatch,
    MentionCount, MessageLinkPreviews, ModAction, ModQueue, NotificationDefault, NsfwAck,
    PluginBroadcast, PollCreateOk, PollEndOk, PollUpdate, PollVoteOk, Pong, Presence,
    PresenceBatch, ReactionUpdate, ReadState, Ready, RolesUpdate, ServerPayload, ServerRestart,
    ServerSettingsUpdate, SidebarPinOk, SidebarPinsUpdate, StickerUpdate, ThreadChanged,
    ThreadCreateOk, ThreadDeleted, ThreadFollowOk, ThreadFollowUpdate, ThreadUpdateOk, Typing,
    UploadPolicyUpdate, UserUpdate, VideoBitrateCap, VoiceChannelSession, VoiceConfig,
    VoiceDisconnected, VoiceE2eeAnnounceIn, VoiceE2eeOfferIn, VoiceLeft, VoiceMoved,
    VoiceRoomWarning, VoiceRosterFrame, VoiceSpeaking, VoiceStateFrame, VoiceTextChat,
    VoiceTokenFrame, VoiceWatching,
};
use owncord_proto::{ClientMsgType, Envelope, ServerMsgType};
use serde_json::Value;
use std::collections::BTreeMap;

/// Every modelled server-to-client type and a decoder for it.
type Decoder = fn(&Value) -> Result<(), String>;

pub(crate) fn decoder(kind: &str) -> Option<Decoder> {
    fn d<T: ServerPayload>(v: &Value) -> Result<(), String> {
        decode_as::<T>(v).map(|_| ())
    }
    Some(match kind {
        "auth_ok" => d::<AuthOk>,
        "auth_error" => d::<AuthError>,
        // One bad list entry is skipped, not refused, so here a skipped
        // entry counts as a failure.
        "ready" => |v| match decode_as::<Ready>(v)?.skipped() {
            0 => Ok(()),
            n => Err(format!("{n} entries skipped")),
        },
        "chat_message" => d::<ChatMessage>,
        "chat_send_ok" => d::<ChatSendOk>,
        "error" => d::<ErrorFrame>,
        "pong" => d::<Pong>,
        "server_restart" => d::<ServerRestart>,
        "chat_edited" => d::<ChatEdited>,
        "chat_deleted" => d::<ChatDeleted>,
        "chat_bulk_deleted" => d::<ChatBulkDeleted>,
        "chat_pinned" => d::<ChatPinned>,
        "thread_create_ok" => d::<ThreadCreateOk>,
        "forum_post_create_ok" => d::<ForumPostCreateOk>,
        "thread_update_ok" => d::<ThreadUpdateOk>,
        "thread_follow_ok" => d::<ThreadFollowOk>,
        "thread_follow_update" => d::<ThreadFollowUpdate>,
        "thread_changed" => d::<ThreadChanged>,
        "thread_deleted" => d::<ThreadDeleted>,
        "reaction_update" => d::<ReactionUpdate>,
        "message_link_previews" => d::<MessageLinkPreviews>,
        "channel_create" => d::<ChannelCreate>,
        "channel_update" => d::<ChannelUpdate>,
        "channel_delete" => d::<ChannelDelete>,
        "voice_token" => d::<VoiceTokenFrame>,
        "voice_state" => d::<VoiceStateFrame>,
        "voice_leave" => d::<VoiceLeft>,
        "voice_moved" => d::<VoiceMoved>,
        "voice_disconnected" => d::<VoiceDisconnected>,
        "voice_speaking" => d::<VoiceSpeaking>,
        "voice_watching" => d::<VoiceWatching>,
        "voice_config" => d::<VoiceConfig>,
        "voice_e2ee_announce" => d::<VoiceE2eeAnnounceIn>,
        "voice_e2ee_offer" => d::<VoiceE2eeOfferIn>,
        // No fixture journey declares the voice_roster feature; its shape is
        // checked by the payload's unit test.
        "voice_roster" => d::<VoiceRosterFrame>,
        "voice_channel_session" => d::<VoiceChannelSession>,
        "voice_room_warning" => d::<VoiceRoomWarning>,
        "call_incoming" => d::<CallIncoming>,
        "call_declined" => d::<CallDeclined>,
        "member_join" => d::<MemberJoin>,
        "member_update" => d::<MemberUpdate>,
        "member_update_batch" => d::<MemberUpdateBatch>,
        "user_update" => d::<UserUpdate>,
        "member_ban" => d::<MemberBan>,
        "roles_update" => d::<RolesUpdate>,
        "member_timeouts" => d::<MemberTimeouts>,
        "read_state" => d::<ReadState>,
        "mention_count" => d::<MentionCount>,
        "channel_activity" => |v| match decode_as::<ChannelActivity>(v)?.channels.skipped() {
            0 => Ok(()),
            n => Err(format!("{n} entries skipped")),
        },
        "presence" => d::<Presence>,
        "presence_batch" => d::<PresenceBatch>,
        "typing" => d::<Typing>,
        "dm_channel_open" => d::<DmChannelOpen>,
        "dm_channel_close" => d::<DmChannelClose>,
        "dm_request" => d::<DmRequest>,
        "sidebar_pins_update" => d::<SidebarPinsUpdate>,
        "sidebar_pin_ok" => d::<SidebarPinOk>,
        "channel_categories" => d::<ChannelCategories>,
        "nsfw_ack" => d::<NsfwAck>,
        "emoji_update" => d::<EmojiUpdate>,
        "sticker_update" => d::<StickerUpdate>,
        "upload_policy" => d::<UploadPolicyUpdate>,
        "server_settings" => d::<ServerSettingsUpdate>,
        "game_activity_policy" => d::<GameActivityPolicy>,
        "video_bitrate_cap" => d::<VideoBitrateCap>,
        "notification_default" => d::<NotificationDefault>,
        "voice_text_chat" => d::<VoiceTextChat>,
        "chat_forward_ok" => d::<ChatForwardOk>,
        "poll_create_ok" => d::<PollCreateOk>,
        "poll_vote_ok" => d::<PollVoteOk>,
        "poll_end_ok" => d::<PollEndOk>,
        "poll_update" => d::<PollUpdate>,
        "mod_queue" => d::<ModQueue>,
        "mod_action" => d::<ModAction>,
        "appeal_status" => d::<AppealStatus>,
        "join_alarm" => d::<JoinAlarm>,
        "command_reply" => d::<CommandReply>,
        "plugin_broadcast" => d::<PluginBroadcast>,
        _ => return None,
    })
}

#[test]
fn every_fixture_type_is_known_to_the_generated_enums() {
    for f in fixtures() {
        let kind = f.frame["type"].as_str().unwrap();
        match f.dir.as_str() {
            "s2c" => assert!(
                ServerMsgType::from_wire(kind).is_some(),
                "{}: unknown s2c type {kind}",
                f.journey
            ),
            "c2s" => assert!(
                ClientMsgType::from_wire(kind).is_some(),
                "{}: unknown c2s type {kind}",
                f.journey
            ),
            other => panic!("bad dir {other}"),
        }
    }
}

#[test]
fn every_modelled_fixture_frame_decodes() {
    let mut decoded: BTreeMap<String, usize> = BTreeMap::new();
    for f in fixtures().iter().filter(|f| f.dir == "s2c") {
        let kind = f.frame["type"].as_str().unwrap();
        let Some(decode) = decoder(kind) else {
            continue;
        };
        if let Err(err) = decode(&f.frame) {
            panic!("{}: {kind} failed: {err}", f.journey);
        }
        *decoded.entry(kind.to_string()).or_default() += 1;
        let env_text = serde_json::to_string(&f.frame).unwrap();
        let env = Envelope::parse(&env_text).unwrap();
        assert_eq!(env.seq, f.frame.get("seq").and_then(Value::as_u64));
        assert_eq!(env.cseq, f.frame.get("cseq").and_then(Value::as_u64));
    }
    for kind in BASELINE {
        assert!(
            decoded.contains_key(*kind),
            "no fixture frame decoded for {kind}: {decoded:?}"
        );
    }
}

/// The coverage baseline: modelled s2c types. Shrink-only (section 5.4): a
/// type leaves this list only through a reviewed PR.
pub(crate) const BASELINE: &[&str] = &[
    "auth_ok",
    "auth_error",
    "ready",
    "chat_message",
    "chat_send_ok",
    "error",
    "pong",
    "server_restart",
    "chat_edited",
    "chat_deleted",
    "chat_bulk_deleted",
    "chat_pinned",
    "reaction_update",
    "channel_create",
    "channel_update",
    "channel_delete",
    "voice_token",
    "voice_state",
    "voice_leave",
    "voice_moved",
    "voice_disconnected",
    "voice_speaking",
    "voice_config",
    "voice_e2ee_announce",
    "voice_e2ee_offer",
    "voice_channel_session",
    "call_incoming",
    "call_declined",
    "member_join",
    "member_update",
    "user_update",
    "member_ban",
    "roles_update",
    "member_timeouts",
    "read_state",
    "mention_count",
    "channel_activity",
    "presence",
    "presence_batch",
    "typing",
    "dm_channel_open",
    "dm_channel_close",
    "dm_request",
    "nsfw_ack",
    "emoji_update",
    "upload_policy",
    "forum_post_create_ok",
    "chat_forward_ok",
    "poll_create_ok",
    "poll_vote_ok",
    "poll_end_ok",
    "poll_update",
    "mod_queue",
    "mod_action",
    "appeal_status",
];

/// Modelled types no epoch-2 fixture journey carries: each has a doc-sample
/// decode test next to its payload instead.
pub(crate) const MODELLED_WITHOUT_FIXTURE: &[&str] = &[
    "voice_room_warning",
    "member_update_batch",
    "message_link_previews",
    "sidebar_pins_update",
    "sidebar_pin_ok",
    "channel_categories",
    "sticker_update",
    "server_settings",
    "game_activity_policy",
    "video_bitrate_cap",
    "notification_default",
    "voice_text_chat",
    "join_alarm",
    "command_reply",
    "plugin_broadcast",
    "thread_create_ok",
    "thread_update_ok",
    "thread_follow_ok",
    "thread_follow_update",
    "thread_changed",
    "thread_deleted",
];

#[test]
fn coverage_baseline_is_modelled() {
    for kind in MODELLED_WITHOUT_FIXTURE {
        assert!(decoder(kind).is_some(), "{kind} lost its decoder");
        assert!(ServerMsgType::from_wire(kind).is_some());
        assert!(
            !fixtures().iter().any(|f| f.frame["type"] == *kind),
            "{kind} has a fixture now: move it to BASELINE"
        );
    }
    for kind in BASELINE {
        assert!(decoder(kind).is_some(), "{kind} lost its decoder");
        assert!(ServerMsgType::from_wire(kind).is_some());
    }
}
