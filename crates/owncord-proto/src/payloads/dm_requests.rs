//! DM message requests (protocol.md `dm_request`; api.md "Message
//! Requests"): the frame that stages or settles a request, and the
//! `GET /api/v1/dm-requests` inbox. The first message from a sender the
//! recipient does not yet trust waits here instead of opening the DM.

use std::fmt;

use serde::{Deserialize, Deserializer};

use super::ServerPayload;
use crate::ServerMsgType;
use crate::ids::{ChannelId, DmRequestId, MessageId, UserId, zero_as_none};

/// Where a request stands. Only `Pending` is waiting in the inbox; the
/// others are what a recipient's decision left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DmRequestState {
    /// Waiting for the recipient.
    Pending,
    /// Accepted: the sender is trusted and the DM is open.
    Accepted,
    /// Ignored: out of the inbox, nothing else changed.
    Ignored,
    /// Deleted: like ignored; the held message stays in the channel.
    Deleted,
    /// Blocked: the sender is blocked as well.
    Blocked,
    /// A state this build does not know. It is not waiting: an unknown
    /// state never keeps a request in the inbox (fail safe, additive rule).
    Unknown,
}

impl DmRequestState {
    /// Parses the wire text; unknown text is [`DmRequestState::Unknown`].
    pub fn from_wire(s: &str) -> Self {
        match s {
            "pending" => Self::Pending,
            "accepted" => Self::Accepted,
            "ignored" => Self::Ignored,
            "deleted" => Self::Deleted,
            "blocked" => Self::Blocked,
            _ => Self::Unknown,
        }
    }

    /// Whether the request still waits for the recipient.
    pub fn is_pending(self) -> bool {
        self == Self::Pending
    }
}

impl<'de> Deserialize<'de> for DmRequestState {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Ok(Self::from_wire(&text))
    }
}

/// The message's author: a stranger's profile. The client must not fetch
/// `avatar` (it can be an external URL) before the recipient accepts.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DmRequestSender {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: String,
    /// Nickname; `""` when unset.
    #[serde(default)]
    pub display_name: String,
    /// Avatar path or URL; `""` when none. Never fetched for a request.
    #[serde(default)]
    pub avatar: String,
}

impl fmt::Debug for DmRequestSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmRequestSender")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The held first message. Content-bearing: `Debug` prints sizes only.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DmRequestPreview {
    /// The held message's id.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub message_id: Option<MessageId>,
    /// Its text; `""` when it carries none.
    #[serde(default)]
    pub content: String,
    /// When it was sent (RFC 3339).
    #[serde(default, deserialize_with = "super::wire::time")]
    pub timestamp: String,
}

impl fmt::Debug for DmRequestPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmRequestPreview")
            .field("message_id", &self.message_id)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// `dm_request` (server to client, unsequenced, not replayed): a request
/// was staged (`pending`, with `preview`) or settled (any other state,
/// `preview` `null`). A client that misses one reads the inbox again.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DmRequest {
    /// The request.
    pub id: DmRequestId,
    /// Where it stands.
    pub state: DmRequestState,
    /// The DM channel that holds the message (not open for the recipient
    /// until the request is accepted).
    pub channel_id: ChannelId,
    /// Who sent it.
    pub sender: DmRequestSender,
    /// The held message; `null` on every transition.
    #[serde(default)]
    pub preview: Option<DmRequestPreview>,
    /// When the request was staged (RFC 3339).
    #[serde(default, deserialize_with = "super::wire::time")]
    pub created_at: String,
    /// When a decision landed; `null` while pending.
    #[serde(default, deserialize_with = "super::wire::opt_time")]
    pub decided_at: Option<String>,
}

impl ServerPayload for DmRequest {
    const TYPE: ServerMsgType = ServerMsgType::DmRequest;
}

/// One waiting request of `GET /api/v1/dm-requests` (the same shape as the
/// frame without `state` and `decided_at`: the list holds only pending ones).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DmRequestItem {
    /// The request.
    pub id: DmRequestId,
    /// The DM channel that holds the message.
    pub channel_id: ChannelId,
    /// Who sent it.
    pub sender: DmRequestSender,
    /// The held message.
    #[serde(default)]
    pub preview: Option<DmRequestPreview>,
    /// When the request was staged (RFC 3339).
    #[serde(default, deserialize_with = "super::wire::time")]
    pub created_at: String,
}

/// `GET /api/v1/dm-requests` reply: the recipient's pending inbox, newest
/// first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DmRequestList {
    /// The waiting requests.
    pub requests: Vec<DmRequestItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Envelope;

    /// The example of protocol.md "dm_request".
    const FRAME: &str = r#"{"type":"dm_request","payload":{"id":1,"state":"pending",
        "channel_id":100,"sender":{"id":7,"username":"stranger","display_name":"",
        "avatar":""},"preview":{"message_id":55,"content":"hi, stranger",
        "timestamp":"2026-09-05T12:00:00Z"},"created_at":"2026-09-05T12:00:00Z",
        "decided_at":null}}"#;

    /// The example of api.md `GET /api/v1/dm-requests`.
    const LIST: &str = r#"{"requests":[{"id":1,"channel_id":42,"sender":{"id":7,
        "username":"stranger","display_name":"","avatar":""},"preview":{
        "message_id":100,"content":"hi, stranger","timestamp":"2026-09-05T12:00:00Z"},
        "created_at":"2026-09-05T12:00:00Z"}]}"#;

    #[test]
    fn the_doc_frame_decodes() {
        let env = Envelope::parse(FRAME).unwrap();
        let r: DmRequest = env.decode().unwrap();
        assert_eq!(r.id.get(), 1);
        assert!(r.state.is_pending());
        assert_eq!(r.channel_id.get(), 100);
        assert_eq!(r.sender.username, "stranger");
        let p = r.preview.unwrap();
        assert_eq!(p.message_id.map(MessageId::get), Some(55));
        assert_eq!(p.content, "hi, stranger");
        assert_eq!(r.decided_at, None);
    }

    #[test]
    fn a_transition_frame_has_no_preview_and_a_decision_time() {
        let text = r#"{"type":"dm_request","payload":{"id":1,"state":"ignored",
            "channel_id":100,"sender":{"id":7,"username":"s"},"preview":null,
            "created_at":"2026-09-05T12:00:00Z","decided_at":"2026-09-05T12:05:00Z"}}"#;
        let r: DmRequest = Envelope::parse(text).unwrap().decode().unwrap();
        assert_eq!(r.state, DmRequestState::Ignored);
        assert!(!r.state.is_pending());
        assert!(r.preview.is_none());
        assert_eq!(r.decided_at.as_deref(), Some("2026-09-05T12:05:00Z"));
    }

    #[test]
    fn every_state_parses_and_an_unknown_one_is_not_waiting() {
        for (text, state) in [
            ("pending", DmRequestState::Pending),
            ("accepted", DmRequestState::Accepted),
            ("ignored", DmRequestState::Ignored),
            ("deleted", DmRequestState::Deleted),
            ("blocked", DmRequestState::Blocked),
            ("snoozed", DmRequestState::Unknown),
        ] {
            assert_eq!(DmRequestState::from_wire(text), state);
        }
        assert!(!DmRequestState::Unknown.is_pending());
    }

    #[test]
    fn the_doc_list_decodes() {
        let list: DmRequestList = serde_json::from_str(LIST).unwrap();
        assert_eq!(list.requests.len(), 1);
        let r = &list.requests[0];
        assert_eq!(r.id.get(), 1);
        assert_eq!(r.channel_id.get(), 42);
        assert_eq!(r.sender.id.get(), 7);
        assert_eq!(r.preview.as_ref().unwrap().content, "hi, stranger");
    }

    #[test]
    fn an_empty_inbox_and_a_request_without_text_decode() {
        let none: DmRequestList = serde_json::from_str(r#"{"requests":[]}"#).unwrap();
        assert!(none.requests.is_empty());
        let item = r#"{"requests":[{"id":3,"channel_id":9,"sender":{"id":2,"username":"a"},
            "preview":null}]}"#;
        let list: DmRequestList = serde_json::from_str(item).unwrap();
        assert!(list.requests[0].preview.is_none());
        assert_eq!(list.requests[0].created_at, "");
    }

    #[test]
    fn a_frame_without_a_state_is_refused() {
        // A missing state must never read as "pending".
        let text = r#"{"type":"dm_request","payload":{"id":1,"channel_id":100,
            "sender":{"id":7,"username":"s"}}}"#;
        assert!(
            Envelope::parse(text)
                .unwrap()
                .decode::<DmRequest>()
                .is_err()
        );
    }

    #[test]
    fn debug_prints_no_message_text() {
        let list: DmRequestList = serde_json::from_str(LIST).unwrap();
        let shown = format!("{list:?}");
        assert!(!shown.contains("hi, stranger"));
        assert!(!shown.contains("stranger"));
    }
}
