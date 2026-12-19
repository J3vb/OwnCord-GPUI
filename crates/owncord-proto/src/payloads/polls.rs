//! Poll frames from the server (protocol.md "Polls"): the acknowledgements
//! and `poll_update`. Decoded for the contract; the polls reducer comes with
//! the feature (section 5.5, "Polls").

use serde::Deserialize;

use super::ServerPayload;
use super::chat::Timestamp;
use crate::ServerMsgType;
use crate::ids::{ChannelId, ClientMessageId, MessageId, UserId};

/// `poll_create_ok` (direct reply to `poll_create`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PollCreateOk {
    /// The poll's message.
    pub message_id: MessageId,
    /// Its channel or DM.
    pub channel_id: ChannelId,
    /// The id the request carried.
    pub client_message_id: ClientMessageId,
    /// Answered from a receipt (a retry): nothing new was stored.
    #[serde(default)]
    pub deduplicated: bool,
}

impl ServerPayload for PollCreateOk {
    const TYPE: ServerMsgType = ServerMsgType::PollCreateOk;
}

/// `poll_vote_ok` (direct reply to `poll_vote`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PollVoteOk {
    /// The poll's message.
    pub message_id: MessageId,
    /// The poll's version after the vote.
    pub version: u64,
    /// The sender's stored selection, sorted.
    pub answer_ids: Vec<i64>,
}

impl ServerPayload for PollVoteOk {
    const TYPE: ServerMsgType = ServerMsgType::PollVoteOk;
}

/// `poll_end_ok` (direct reply to `poll_end`); the final counts come as
/// `poll_update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct PollEndOk {
    /// The poll's message.
    pub message_id: MessageId,
}

impl ServerPayload for PollEndOk {
    const TYPE: ServerMsgType = ServerMsgType::PollEndOk;
}

/// One answer's count in `poll_update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct PollCount {
    /// Answer id (1 to n in creation order).
    pub answer_id: i64,
    /// Voters who picked it.
    pub count: u64,
}

/// `poll_update` (sequenced): a poll's whole state at `version`. A client
/// keeps the highest version per poll and drops frames below it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PollUpdate {
    /// The channel or DM.
    pub channel_id: ChannelId,
    /// The poll's message.
    pub message_id: MessageId,
    /// Rises by one on every vote change and on the end.
    pub version: u64,
    /// Distinct voters.
    pub total_voters: u64,
    /// Absolute counts, every answer listed.
    pub counts: Vec<PollCount>,
    /// The poll ended.
    pub ended: bool,
    /// When it ended; `null` while open.
    #[serde(default)]
    pub ended_at: Option<Timestamp>,
    /// On a vote: the voter.
    #[serde(default)]
    pub user_id: Option<UserId>,
    /// On a vote: the voter's new selection (`[]` for a removal).
    #[serde(default)]
    pub answer_ids: Option<Vec<i64>>,
}

impl ServerPayload for PollUpdate {
    const TYPE: ServerMsgType = ServerMsgType::PollUpdate;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_has_no_voter_and_a_vote_names_one() {
        let end: PollUpdate = serde_json::from_str(
            r#"{"channel_id":9,"message_id":1104,"version":4,"total_voters":5,"counts":[{"answer_id":1,"count":2}],"ended":true,"ended_at":"2026-12-16T12:00:00Z"}"#,
        )
        .unwrap();
        assert!(end.user_id.is_none() && end.answer_ids.is_none());
        let vote: PollUpdate = serde_json::from_str(
            r#"{"channel_id":9,"message_id":1104,"version":3,"total_voters":5,"counts":[],"ended":false,"ended_at":null,"user_id":17,"answer_ids":[]}"#,
        )
        .unwrap();
        assert_eq!(vote.answer_ids, Some(Vec::new()));
    }
}
