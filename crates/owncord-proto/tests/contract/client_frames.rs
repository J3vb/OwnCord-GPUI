//! Client to server: the frames this client builds carry the keys the
//! recorded ones do.

use super::fixtures::{DIR, fixtures, shape};
use owncord_proto::payloads::{
    Auth, CallDecline, CallRing, ChatDelete, ChatEdit, ChatForward, ChatSend, ForumPostCreate,
    MarkRead, MarkUnread, NewPollAnswer, Ping, PollCreate, PollEnd, PollVote, PresenceUpdate,
    ReactionAdd, ReactionRemove, ReactionTarget, TypingStart, VoiceCamera, VoiceDeafen,
    VoiceE2eeAnnounceOut, VoiceE2eeOfferOut, VoiceJoin, VoiceLeaveRequest, VoiceModDeafen,
    VoiceModKick, VoiceModMove, VoiceModMute, VoiceMute, VoiceScreenshare, VoiceSpeak,
    VoiceTokenRefresh, VoiceWatch,
};
use owncord_proto::{
    ChannelId, ClientFrame, ClientMsgType, MessageId, PROTOCOL_EPOCH, TagId, UserId,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;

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
    "listening_update",
    "sidebar_pin",
    "thread_create",
    "thread_delete",
    "thread_focus",
    "thread_follow",
    "thread_update",
    "voice_status_set",
];

/// Types this client does not send yet.
const NOT_SENT: &[&str] = &["chat_command"];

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
