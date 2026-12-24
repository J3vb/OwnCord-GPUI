//! Protocol contract tests (docs/architecture.md sections 5.4 and 12):
//! fixture decode, c2s key sets, type flips, the coverage baseline, and the
//! single pinned OwnCord commit.
//!
//! Fixtures are OwnCord's frozen epoch-2 wire transcripts, copied unedited
//! into `fixtures/epoch-2/`. Their placeholders (`"<id:number>"`, ...) are
//! replaced by values of the stated JSON type before decoding.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: helpers outside #[test] fns in an integration test; clippy.toml allows these in tests"
)]

#[path = "contract/fixtures.rs"]
mod fixtures;

use owncord_proto::payloads::{
    AppealStatus, Auth, AuthError, AuthOk, CallDecline, CallDeclined, CallIncoming, CallRing,
    ChannelActivity, ChannelCategories, ChannelCreate, ChannelDelete, ChannelUpdate,
    ChatBulkDeleted, ChatDelete, ChatDeleted, ChatEdit, ChatEdited, ChatForward, ChatForwardOk,
    ChatMessage, ChatPinned, ChatSend, ChatSendOk, CommandReply, DmChannelClose, DmChannelOpen,
    DmRequest, EmojiUpdate, ErrorFrame, ForumPostCreate, ForumPostCreateOk, GameActivityPolicy,
    JoinAlarm, MarkRead, MarkUnread, MemberBan, MemberJoin, MemberTimeouts, MemberUpdate,
    MemberUpdateBatch, MentionCount, MessageLinkPreviews, ModAction, ModQueue, NewPollAnswer,
    NotificationDefault, NsfwAck, Ping, PluginBroadcast, PollCreate, PollCreateOk, PollEnd,
    PollEndOk, PollUpdate, PollVote, PollVoteOk, Pong, Presence, PresenceBatch, PresenceUpdate,
    ReactionAdd, ReactionRemove, ReactionTarget, ReactionUpdate, ReadState, Ready, RolesUpdate,
    ServerPayload, ServerRestart, ServerSettingsUpdate, SidebarPinOk, SidebarPinsUpdate,
    StickerUpdate, ThreadChanged, ThreadCreateOk, ThreadDeleted, ThreadFollowOk,
    ThreadFollowUpdate, ThreadUpdateOk, Typing, TypingStart, UploadPolicyUpdate, UserUpdate,
    VideoBitrateCap, VoiceCamera, VoiceChannelSession, VoiceConfig, VoiceDeafen, VoiceDisconnected,
    VoiceE2eeAnnounceIn, VoiceE2eeAnnounceOut, VoiceE2eeOfferIn, VoiceE2eeOfferOut, VoiceJoin,
    VoiceLeaveRequest, VoiceLeft, VoiceModDeafen, VoiceModKick, VoiceModMove, VoiceModMute,
    VoiceMoved, VoiceMute, VoiceRoomWarning, VoiceRosterFrame, VoiceScreenshare, VoiceSpeak,
    VoiceSpeaking, VoiceStateFrame, VoiceTextChat, VoiceTokenFrame, VoiceTokenRefresh, VoiceWatch,
    VoiceWatching,
};
use owncord_proto::{
    ChannelId, ClientFrame, ClientMsgType, Envelope, MessageId, OWNCORD_COMMIT, PROTOCOL_EPOCH,
    ServerMsgType, TagId, UserId,
};
use secrecy::SecretString;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const DIR: &str = env!("CARGO_MANIFEST_DIR");

struct Frame {
    journey: String,
    dir: String,
    frame: Value,
}

fn fixtures() -> Vec<Frame> {
    let dir = PathBuf::from(DIR).join("fixtures").join("epoch-2");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    assert!(names.len() >= 30, "fixtures missing: {names:?}");
    let mut out = Vec::new();
    let mut counter = 0_i64;
    for name in names {
        let text = fixtures::read_fixture(DIR, &format!("epoch-2/{name}")).unwrap();
        let mut doc: Value = serde_json::from_str(&text).unwrap();
        substitute(&mut doc, &mut counter);
        let journey = doc["journey"].as_str().unwrap().to_string();
        for (_conn, frames) in doc["connections"].as_object().unwrap() {
            for f in frames.as_array().unwrap() {
                out.push(Frame {
                    journey: journey.clone(),
                    dir: f["dir"].as_str().unwrap().to_string(),
                    frame: f["frame"].clone(),
                });
            }
        }
    }
    out
}

/// Replaces `"<name:type>"` placeholders with a value of that JSON type. A
/// `client_message_id` gets the protocol's `<13-digit ms>:<uuid v4>` form.
fn substitute(v: &mut Value, counter: &mut i64) {
    substitute_in(v, "", counter);
}

fn substitute_in(v: &mut Value, key: &str, counter: &mut i64) {
    match v {
        Value::String(s) if key == "client_message_id" && s == "<id:string>" => {
            *counter += 1;
            *v = json!(format!(
                "1794657600000:00000000-0000-4000-8000-{:012}",
                *counter
            ));
        }
        Value::String(s) if s.starts_with('<') && s.ends_with('>') => {
            let kind = s
                .rsplit(':')
                .next()
                .unwrap_or_default()
                .trim_end_matches('>');
            let name = s
                .trim_start_matches('<')
                .split(':')
                .next()
                .unwrap_or_default();
            *counter += 1;
            *v = match (name, kind) {
                (_, "null") => Value::Null,
                ("ts", "string") => json!("2026-12-16 12:00:00"),
                ("clock", "number") => json!(1_794_657_600_000_i64 + *counter),
                (_, "number") => json!(*counter),
                ("id", "string") => json!(format!("00000000-0000-4000-8000-{:012}", *counter)),
                (_, "string") => json!(format!("placeholder-{counter}")),
                other => panic!("unknown placeholder {other:?}"),
            };
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|i| substitute_in(i, key, counter)),
        Value::Object(map) => map
            .iter_mut()
            .for_each(|(k, i)| substitute_in(i, k, counter)),
        _ => {}
    }
}

/// Decodes one frame as `T` through the real envelope path.
fn decode_as<T: ServerPayload>(frame: &Value) -> Result<T, String> {
    let text = serde_json::to_string(frame).unwrap();
    let env = Envelope::parse(&text).map_err(|e| e.to_string())?;
    env.decode::<T>().map_err(|e| e.to_string())
}

/// Every modelled server-to-client type and a decoder for it.
type Decoder = fn(&Value) -> Result<(), String>;

fn decoder(kind: &str) -> Option<Decoder> {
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
const BASELINE: &[&str] = &[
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
const MODELLED_WITHOUT_FIXTURE: &[&str] = &[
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

fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn shape(v: &Value) -> BTreeMap<String, &'static str> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), json_type(v)))
        .collect()
}

/// Builds the frame this client would send for the same request.
fn ours(kind: &str, fixture: &Value) -> Option<String> {
    let p = &fixture["payload"];
    let id = fixture
        .get("id")
        .and_then(Value::as_str)
        .and_then(owncord_proto::RequestId::parse);
    Some(match kind {
        "auth" => {
            let auth = Auth {
                token: SecretString::from(p["token"].as_str().unwrap()),
                last_seq: p["last_seq"].as_u64().unwrap(),
                epoch: u32::try_from(p["epoch"].as_u64().unwrap()).unwrap(),
                active_channel_id: p
                    .get("active_channel_id")
                    .and_then(Value::as_i64)
                    .and_then(ChannelId::new),
                full_state: p
                    .get("full_state")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                wake: p.get("wake").and_then(Value::as_bool).unwrap_or(false),
                identity_public_key: p
                    .get("identity_public_key")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                features: Vec::new(),
            };
            ClientFrame::new(id, &auth).to_json().unwrap()
        }
        "chat_send" => {
            let send = ChatSend {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                content: p["content"].as_str().unwrap().to_string(),
                reply_to: p
                    .get("reply_to")
                    .and_then(Value::as_i64)
                    .and_then(MessageId::new),
                reply_ping: p
                    .get("reply_ping")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                attachments: p
                    .get("attachments")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
                    .unwrap_or_default(),
                client_message_id: p
                    .get("client_message_id")
                    .and_then(Value::as_str)
                    .map(|s| owncord_proto::ClientMessageId::parse(s).unwrap()),
                sticker_id: p.get("sticker_id").and_then(Value::as_i64),
            };
            ClientFrame::new(id, &send).to_json().unwrap()
        }
        "ping" => ClientFrame::new(id, &Ping {}).to_json().unwrap(),
        "chat_edit" => {
            let edit = ChatEdit {
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
                content: p["content"].as_str().unwrap().to_string(),
            };
            ClientFrame::new(id, &edit).to_json().unwrap()
        }
        "chat_delete" => {
            let delete = ChatDelete {
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &delete).to_json().unwrap()
        }
        "reaction_add" | "reaction_remove" => {
            let target = ReactionTarget {
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
                emoji: p["emoji"].as_str().unwrap().to_string(),
            };
            if kind == "reaction_add" {
                ClientFrame::new(id, &ReactionAdd(target))
                    .to_json()
                    .unwrap()
            } else {
                ClientFrame::new(id, &ReactionRemove(target))
                    .to_json()
                    .unwrap()
            }
        }
        "voice_join" => {
            let join = VoiceJoin {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                user_initiated: p
                    .get("user_initiated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                password: p.get("password").and_then(Value::as_str).map(Into::into),
            };
            ClientFrame::new(id, &join).to_json().unwrap()
        }
        "voice_leave" => ClientFrame::new(id, &VoiceLeaveRequest {})
            .to_json()
            .unwrap(),
        "voice_token_refresh" => ClientFrame::new(id, &VoiceTokenRefresh {})
            .to_json()
            .unwrap(),
        "voice_e2ee_offer" => {
            let offer = VoiceE2eeOfferOut {
                target_user_id: UserId::new(p["target_user_id"].as_i64().unwrap()).unwrap(),
                encrypted_key: p["encrypted_key"].as_str().unwrap().to_string(),
                iv: p["iv"].as_str().unwrap().to_string(),
            };
            ClientFrame::new(id, &offer).to_json().unwrap()
        }
        "call_ring" => {
            let ring = CallRing {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &ring).to_json().unwrap()
        }
        "call_decline" => {
            let decline = CallDecline {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &decline).to_json().unwrap()
        }
        "voice_mod_mute" => {
            let mute = VoiceModMute {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                user_id: UserId::new(p["user_id"].as_i64().unwrap()).unwrap(),
                muted: p["muted"].as_bool().unwrap(),
            };
            ClientFrame::new(id, &mute).to_json().unwrap()
        }
        "voice_mod_deafen" => {
            let deafen = VoiceModDeafen {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                user_id: UserId::new(p["user_id"].as_i64().unwrap()).unwrap(),
                deafened: p["deafened"].as_bool().unwrap(),
            };
            ClientFrame::new(id, &deafen).to_json().unwrap()
        }
        "voice_mod_move" => {
            let mv = VoiceModMove {
                user_id: UserId::new(p["user_id"].as_i64().unwrap()).unwrap(),
                to_channel_id: ChannelId::new(p["to_channel_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &mv).to_json().unwrap()
        }
        "voice_mod_kick" => {
            let kick = VoiceModKick {
                user_id: UserId::new(p["user_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &kick).to_json().unwrap()
        }
        "voice_mute" => ClientFrame::new(
            id,
            &VoiceMute {
                muted: p["muted"].as_bool().unwrap(),
            },
        )
        .to_json()
        .unwrap(),
        "voice_camera" => ClientFrame::new(
            id,
            &VoiceCamera {
                enabled: p["enabled"].as_bool().unwrap(),
            },
        )
        .to_json()
        .unwrap(),
        "voice_screenshare" => ClientFrame::new(
            id,
            &VoiceScreenshare {
                enabled: p["enabled"].as_bool().unwrap(),
            },
        )
        .to_json()
        .unwrap(),
        "voice_deafen" => ClientFrame::new(
            id,
            &VoiceDeafen {
                deafened: p["deafened"].as_bool().unwrap(),
            },
        )
        .to_json()
        .unwrap(),
        "voice_speak" => ClientFrame::new(
            id,
            &VoiceSpeak {
                speaking: p["speaking"].as_bool(),
            },
        )
        .to_json()
        .unwrap(),
        "voice_watch" => {
            let watch = VoiceWatch {
                user_ids: p["user_ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| UserId::new(v.as_i64().unwrap()).unwrap())
                    .collect(),
                music_id: p
                    .get("music_id")
                    .and_then(Value::as_i64)
                    .and_then(UserId::new),
            };
            ClientFrame::new(id, &watch).to_json().unwrap()
        }
        "mark_read" => {
            let read = MarkRead {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                message_id: p
                    .get("message_id")
                    .and_then(Value::as_i64)
                    .and_then(MessageId::new),
            };
            ClientFrame::new(id, &read).to_json().unwrap()
        }
        "mark_unread" => {
            let unread = MarkUnread {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &unread).to_json().unwrap()
        }
        "forum_post_create" => {
            let list = |key: &str| p.get(key).and_then(Value::as_array).cloned();
            let post = ForumPostCreate {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                name: p["name"].as_str().unwrap().to_string(),
                content: p["content"].as_str().unwrap().to_string(),
                attachments: list("attachments")
                    .unwrap_or_default()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect(),
                tag_ids: list("tag_ids")
                    .unwrap_or_default()
                    .iter()
                    .map(|v| TagId::new(v.as_i64().unwrap()).unwrap())
                    .collect(),
                client_message_id: owncord_proto::ClientMessageId::parse(
                    p["client_message_id"].as_str().unwrap(),
                )
                .unwrap(),
            };
            ClientFrame::new(id, &post).to_json().unwrap()
        }
        "chat_forward" => {
            let forward = ChatForward {
                client_message_id: owncord_proto::ClientMessageId::new(1_773_484_200_000, [7; 16])
                    .unwrap(),
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &forward).to_json().unwrap()
        }
        "poll_create" => {
            let answers = p["answers"].as_array().unwrap();
            let poll = PollCreate {
                client_message_id: owncord_proto::ClientMessageId::new(1_773_484_200_000, [7; 16])
                    .unwrap(),
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
                question: p["question"].as_str().unwrap().to_string(),
                answers: answers
                    .iter()
                    .map(|a| NewPollAnswer {
                        text: a["text"].as_str().unwrap().to_string(),
                        emoji: a.get("emoji").and_then(Value::as_str).map(str::to_string),
                    })
                    .collect(),
                duration_hours: 24,
                allow_multiselect: p["allow_multiselect"].as_bool().unwrap(),
            };
            ClientFrame::new(id, &poll).to_json().unwrap()
        }
        "poll_vote" => {
            let vote = PollVote {
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
                answer_ids: vec![1; p["answer_ids"].as_array().unwrap().len()],
            };
            ClientFrame::new(id, &vote).to_json().unwrap()
        }
        "poll_end" => {
            let end = PollEnd {
                message_id: MessageId::new(p["message_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &end).to_json().unwrap()
        }
        "typing_start" => {
            let typing = TypingStart {
                channel_id: ChannelId::new(p["channel_id"].as_i64().unwrap()).unwrap(),
            };
            ClientFrame::new(id, &typing).to_json().unwrap()
        }
        "presence_update" => {
            let presence = PresenceUpdate {
                status: serde_json::from_value(p["status"].clone()).unwrap(),
                custom_status: p
                    .get("custom_status")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                custom_status_expires_in: p.get("custom_status_expires_in").and_then(Value::as_i64),
            };
            ClientFrame::new(id, &presence).to_json().unwrap()
        }
        "voice_e2ee_announce" => {
            let announce = VoiceE2eeAnnounceOut {
                public_key: p["public_key"].as_str().unwrap().to_string(),
                signature: p["signature"].as_str().unwrap().to_string(),
                identity_public_key: String::new(),
                video_decode: Vec::new(),
                key_slots: true,
                bound_offers: true,
            };
            ClientFrame::new(id, &announce).to_json().unwrap()
        }
        _ => return None,
    })
}

/// Keys this client sends on top of the recorded frame, on purpose.
const ADDED_KEYS: &[(&str, &[&str])] = &[(
    "voice_e2ee_announce",
    &[
        "identity_public_key",
        "video_decode",
        "key_slots",
        "bound_offers",
    ],
)];

/// Types this client sends for which the server records no frame at the
/// pinned commit.
const NO_FIXTURE: &[&str] = &[
    "activity_update",
    "channel_focus",
    "sidebar_pin",
    "thread_create",
    "thread_delete",
    "thread_focus",
    "thread_follow",
    "thread_update",
    "voice_status_set",
];

/// Types this client does not send yet.
const NOT_SENT: &[&str] = &["chat_command", "listening_update"];

/// Every `ClientMsgType` this crate has a payload for, read from the source.
fn types_with_a_payload() -> BTreeSet<&'static str> {
    let dir = PathBuf::from(DIR).join("src").join("payloads");
    let source: String = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    ClientMsgType::ALL
        .iter()
        .filter(|t| {
            let variant: String = t
                .as_str()
                .split('_')
                .map(|w| w[..1].to_uppercase() + &w[1..])
                .collect();
            source.contains(&format!("ClientMsgType = ClientMsgType::{variant};"))
        })
        .map(|t| t.as_str())
        .collect()
}

#[test]
fn every_type_we_send_is_compared_or_listed() {
    let compared: BTreeSet<String> = fixtures()
        .iter()
        .filter(|f| f.dir == "c2s")
        .filter_map(|f| {
            let kind = f.frame["type"].as_str().unwrap();
            ours(kind, &f.frame).map(|_| kind.to_string())
        })
        .collect();
    let with_payload = types_with_a_payload();
    for t in ClientMsgType::ALL {
        let kind = t.as_str();
        let listed = [
            compared.contains(kind),
            NO_FIXTURE.contains(&kind),
            NOT_SENT.contains(&kind),
        ];
        assert_eq!(
            listed.iter().filter(|l| **l).count(),
            1,
            "{kind}: compare it with a fixture in `ours`, or list it once"
        );
        assert_eq!(
            with_payload.contains(kind),
            !NOT_SENT.contains(&kind),
            "{kind}: NOT_SENT and the payload types disagree"
        );
    }
}

#[test]
fn c2s_frames_we_build_match_fixture_key_sets() {
    for f in fixtures().iter().filter(|f| f.dir == "c2s") {
        let kind = f.frame["type"].as_str().unwrap();
        let Some(text) = ours(kind, &f.frame) else {
            continue;
        };
        let built: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            shape(&built),
            shape(&f.frame),
            "{}: {kind} envelope keys",
            f.journey
        );
        let mut payload = shape(&built["payload"]);
        for (_, added) in ADDED_KEYS.iter().filter(|(k, _)| *k == kind) {
            for key in *added {
                assert!(
                    payload.remove(*key).is_some(),
                    "{kind}: {key} is listed as added but not sent"
                );
            }
        }
        assert_eq!(
            payload,
            shape(&f.frame["payload"]),
            "{}: {kind} payload keys and types",
            f.journey
        );
    }
}

#[test]
fn auth_payload_sends_this_build_s_epoch() {
    let resume = fixtures()
        .into_iter()
        .find(|f| f.journey == "resume-replay" && f.frame["type"] == "auth")
        .unwrap();
    assert_eq!(resume.frame["payload"]["epoch"], json!(PROTOCOL_EPOCH));
    assert!(resume.frame["payload"].get("active_channel_id").is_some());
}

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

#[test]
fn owncord_parse_is_pinned_to_the_schema_commit() {
    let manifest = std::fs::read_to_string(PathBuf::from(DIR).join("../../Cargo.toml")).unwrap();
    let line = manifest
        .lines()
        .find(|l| l.starts_with("owncord-parse"))
        .expect("owncord-parse in [workspace.dependencies]");
    assert!(
        line.contains(&format!("rev = \"{OWNCORD_COMMIT}\"")),
        "owncord-parse rev differs from schema/OWNCORD_COMMIT: {line}"
    );
    let commit = std::fs::read_to_string(PathBuf::from(DIR).join("schema/OWNCORD_COMMIT")).unwrap();
    assert_eq!(commit.trim(), OWNCORD_COMMIT);
}

#[test]
fn ping_pong_round() {
    let frames = fixtures();
    assert!(
        frames
            .iter()
            .any(|f| f.dir == "c2s" && f.frame["type"] == "ping")
    );
    let pong = frames
        .iter()
        .find(|f| f.dir == "s2c" && f.frame["type"] == "pong")
        .unwrap();
    assert!(decode_as::<Pong>(&pong.frame).is_ok());
}
