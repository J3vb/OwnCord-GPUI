//! Direct message shapes (protocol.md "Direct Messages", "Initial State
//! (ready)" `dm_channels[]`; api.md "Direct Messages"): one summary shape for
//! `ready.dm_channels`, `dm_channel_open` and `GET /api/v1/dms`, plus
//! `dm_channel_close` and the open/close REST bodies.

use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

use super::{Entries, ServerPayload, UserStatus};
use crate::ServerMsgType;
use crate::ids::{ChannelId, MessageId, UserId, zero_as_none};

/// A DM participant as the reader sees them. `status` is viewer-adjusted:
/// an invisible participant reads as offline.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DmUser {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: String,
    /// Nickname; `""` when unset (older servers omit it).
    #[serde(default)]
    pub display_name: String,
    /// Avatar path or URL; `""` when none.
    #[serde(default)]
    pub avatar: String,
    /// Presence as this reader sees it.
    #[serde(default)]
    pub status: UserStatus,
}

impl fmt::Debug for DmUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmUser")
            .field("id", &self.id)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// One DM conversation from the reader's seat. Content-bearing (the last
/// line and a group's name): `Debug` prints ids and sizes only.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DmSummary {
    /// The DM's channel id.
    pub channel_id: ChannelId,
    /// Group name; `""` for a 1:1 DM and an unnamed group.
    #[serde(default)]
    pub name: String,
    /// A group DM (stored, not derived from the participant count).
    #[serde(default)]
    pub is_group: bool,
    /// The other participant of a 1:1 DM (backward compatibility; for a
    /// group the first of `recipients`). `None` for a group nobody else is
    /// left in, which the server writes as a user with id 0.
    #[serde(default, deserialize_with = "somebody")]
    pub recipient: Option<DmUser>,
    /// Everyone but the reader; older servers send only `recipient`.
    #[serde(default)]
    pub recipients: Option<Vec<DmUser>>,
    /// A group's owner; absent for a 1:1 DM.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub owner_id: Option<UserId>,
    /// A group's icon file URL; `""` when none.
    #[serde(default)]
    pub icon: String,
    /// Newest live message; `null`/`0` when empty.
    #[serde(deserialize_with = "zero_as_none")]
    pub last_message_id: Option<MessageId>,
    /// The newest message's text (a preview).
    pub last_message: String,
    /// The newest message's time (RFC 3339); `""` when empty.
    #[serde(deserialize_with = "super::wire::time")]
    pub last_message_at: String,
    /// Unread messages, capped at 100.
    pub unread_count: u32,
    /// Unread mentions.
    #[serde(default)]
    pub mention_count: u32,
    /// The reader's read pointer; absent on `dm_channel_open`.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub last_read_message_id: Option<MessageId>,
}

/// A user block whose id 0 (or `null`) means nobody.
fn somebody<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DmUser>, D::Error> {
    let raw = serde_json::Value::deserialize(d)?;
    if raw.is_null() || raw.get("id").and_then(serde_json::Value::as_i64) == Some(0) {
        return Ok(None);
    }
    serde_json::from_value(raw)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

impl DmSummary {
    /// Everyone but the reader: `recipients`, or `recipient` alone on an
    /// older server.
    pub fn others(&self) -> Vec<DmUser> {
        match (&self.recipients, &self.recipient) {
            (Some(all), _) => all.clone(),
            (None, Some(one)) => vec![one.clone()],
            (None, None) => Vec::new(),
        }
    }
}

impl fmt::Debug for DmSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmSummary")
            .field("channel_id", &self.channel_id)
            .field("is_group", &self.is_group)
            .field("name_len", &self.name.len())
            .field("recipients", &self.others().len())
            .field("last_message_id", &self.last_message_id)
            .field("last_message_len", &self.last_message.len())
            .field("unread_count", &self.unread_count)
            .finish_non_exhaustive()
    }
}

/// `dm_channel_open` (server to client, unsequenced, not replayed): the
/// full summary; the client replaces what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct DmChannelOpen(pub DmSummary);

impl ServerPayload for DmChannelOpen {
    const TYPE: ServerMsgType = ServerMsgType::DmChannelOpen;
}

/// `dm_channel_close` (server to client): the reader closed or left the DM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct DmChannelClose {
    /// The DM.
    pub channel_id: ChannelId,
}

impl ServerPayload for DmChannelClose {
    const TYPE: ServerMsgType = ServerMsgType::DmChannelClose;
}

/// `GET /api/v1/dms` reply: every open DM, most recent first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DmList {
    /// The DMs.
    pub dm_channels: Entries<DmSummary>,
}

/// `POST /api/v1/dms` request body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OpenDmRequest {
    /// The other user.
    pub recipient_id: UserId,
}

/// `POST /api/v1/dms` reply (200 reopened, 201 created). Reopening emits no
/// frame to the caller, so the caller learns the DM from this body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct OpenDmReply {
    /// The DM.
    pub channel_id: ChannelId,
    /// A new DM (201).
    #[serde(default)]
    pub created: bool,
}

/// `POST /api/v1/dms/group` request body (2 to 9 other users).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateGroupDmRequest {
    /// The other members.
    pub recipient_ids: Vec<UserId>,
    /// The group's name (at most 100 characters); `""` for an unnamed group.
    pub name: String,
}

/// `PATCH /api/v1/dms/{id}` request body: `""` clears the name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenameGroupDmRequest {
    /// The new name.
    pub name: String,
}

/// `POST /api/v1/dms/{id}/members` request body (1 to 9 users).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddGroupMembersRequest {
    /// The people to add.
    pub user_ids: Vec<UserId>,
}

/// `PUT /api/v1/dms/{id}/owner` request body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TransferGroupOwnerRequest {
    /// The new owner, a current member.
    pub user_id: UserId,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC_SAMPLE: &str = r#"{
        "channel_id": 100, "name": "Lunch crew", "is_group": true, "owner_id": 2, "icon": "",
        "recipient": {"id": 2, "username": "jordan", "display_name": "Jo",
                      "avatar": "/api/v1/files/uuid", "status": "online"},
        "recipients": [
          {"id": 2, "username": "jordan", "display_name": "Jo",
           "avatar": "/api/v1/files/uuid", "status": "online"},
          {"id": 3, "username": "sam", "display_name": "", "avatar": "", "status": "idle"}
        ],
        "last_message_id": null, "last_message": "", "last_message_at": "",
        "unread_count": 0
    }"#;

    #[test]
    fn doc_sample_decodes_as_a_group() {
        let s: DmSummary = serde_json::from_str(DOC_SAMPLE).unwrap();
        assert!(s.is_group);
        assert_eq!(s.others().len(), 2);
        assert_eq!(s.others()[1].status, UserStatus::Idle);
        assert_eq!(s.owner_id, UserId::new(2));
        assert!(s.last_message_id.is_none() && s.last_read_message_id.is_none());
    }

    #[test]
    fn an_older_server_without_recipients_falls_back_to_recipient() {
        let s: DmSummary = serde_json::from_str(
            r#"{"channel_id": 5, "recipient": {"id": 9, "username": "a", "avatar": "", "status": "away"},
                "last_message_id": 0, "last_message": "", "last_message_at": "",
                "unread_count": 2, "mention_count": 1, "last_read_message_id": 0}"#,
        )
        .unwrap();
        assert!(!s.is_group);
        let others = s.others();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].status, UserStatus::Offline);
        assert_eq!(s.unread_count, 2);
    }

    /// The server's `recipient` is a struct, never `null`: with nobody else
    /// left in a group it is the zero value.
    #[test]
    fn a_group_with_nobody_left_has_no_recipient() {
        let text = r#"{"channel_id": 8, "name": "", "is_group": true, "owner_id": 1, "icon": "",
            "recipient": {"id": 0, "username": "", "avatar": "", "status": "", "display_name": ""},
            "recipients": [], "last_message_id": 12, "last_message": "bye",
            "last_message_at": "2026-12-22 10:26:35", "unread_count": 0, "mention_count": 0}"#;
        let s: DmSummary = serde_json::from_str(text).unwrap();
        assert!(s.recipient.is_none() && s.others().is_empty());
        assert_eq!(s.last_message_at, "2026-12-22T10:26:35Z");
        let null = text.replace(
            r#"{"id": 0, "username": "", "avatar": "", "status": "", "display_name": ""}"#,
            "null",
        );
        assert_eq!(serde_json::from_str::<DmSummary>(&null).unwrap(), s);
        let bad = text.replace(r#""id": 0"#, r#""id": -4"#);
        assert!(serde_json::from_str::<DmSummary>(&bad).is_err());
    }

    #[test]
    fn debug_prints_no_content() {
        let s: DmSummary = serde_json::from_str(DOC_SAMPLE).unwrap();
        let text = format!("{s:?}");
        assert!(!text.contains("Lunch") && !text.contains("jordan"));
    }

    #[test]
    fn open_request_and_reply() {
        let body = serde_json::to_string(&OpenDmRequest {
            recipient_id: UserId::new(2).unwrap(),
        })
        .unwrap();
        assert_eq!(body, r#"{"recipient_id":2}"#);
        let r: OpenDmReply = serde_json::from_str(
            r#"{"channel_id": 100, "recipient": {"id": 2, "username": "j"}, "created": false}"#,
        )
        .unwrap();
        assert_eq!(r.channel_id, ChannelId::new(100).unwrap());
    }

    #[test]
    fn group_request_bodies_match_the_docs() {
        let u = |n| UserId::new(n).unwrap();
        let create = serde_json::to_string(&CreateGroupDmRequest {
            recipient_ids: vec![u(2), u(3)],
            name: "Lunch crew".into(),
        })
        .unwrap();
        assert_eq!(create, r#"{"recipient_ids":[2,3],"name":"Lunch crew"}"#);
        let rename = serde_json::to_string(&RenameGroupDmRequest {
            name: String::new(),
        })
        .unwrap();
        assert_eq!(rename, r#"{"name":""}"#);
        let add = serde_json::to_string(&AddGroupMembersRequest {
            user_ids: vec![u(4), u(5)],
        })
        .unwrap();
        assert_eq!(add, r#"{"user_ids":[4,5]}"#);
        let owner = serde_json::to_string(&TransferGroupOwnerRequest { user_id: u(3) }).unwrap();
        assert_eq!(owner, r#"{"user_id":3}"#);
    }
}
