//! Polls (protocol.md "poll_create" to "poll_update"): the frames that post
//! a poll, vote on it and end it, their acknowledgements, and the `poll`
//! block a poll message carries.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::chat::Timestamp;
use super::{ClientPayload, ServerPayload};
use crate::ids::{ChannelId, ClientMessageId, MessageId, UserId};
use crate::{ClientMsgType, ServerMsgType};

/// The longest question, in characters.
pub const MAX_POLL_QUESTION_CHARS: usize = 300;
/// The longest answer, in characters.
pub const MAX_POLL_ANSWER_CHARS: usize = 55;
/// Fewest answers of a poll.
pub const MIN_POLL_ANSWERS: usize = 2;
/// Most answers of a poll.
pub const MAX_POLL_ANSWERS: usize = 10;
/// How long a poll may run, in hours.
pub const POLL_HOURS: [u32; 6] = [1, 4, 8, 24, 72, 168];

/// An answer of a poll being posted.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct NewPollAnswer {
    /// 1 to [`MAX_POLL_ANSWER_CHARS`] characters, on one line.
    pub text: String,
    /// A Unicode emoji or a `:shortcode:`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
}

/// `poll_create` (client to server): posts a poll as a message.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PollCreate {
    /// A retry carries the same id, so the poll is never posted twice.
    pub client_message_id: ClientMessageId,
    /// The channel, thread or DM.
    pub channel_id: ChannelId,
    /// 1 to [`MAX_POLL_QUESTION_CHARS`] characters, on one line.
    pub question: String,
    /// [`MIN_POLL_ANSWERS`] to [`MAX_POLL_ANSWERS`] of them.
    pub answers: Vec<NewPollAnswer>,
    /// One of [`POLL_HOURS`].
    pub duration_hours: u32,
    /// A voter may pick several answers.
    pub allow_multiselect: bool,
}

impl ClientPayload for PollCreate {
    const TYPE: ClientMsgType = ClientMsgType::PollCreate;
}

impl fmt::Debug for NewPollAnswer {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPollAnswer")
            .field("text_len", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for PollCreate {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PollCreate")
            .field("client_message_id", &self.client_message_id)
            .field("channel_id", &self.channel_id)
            .field("question_len", &self.question.len())
            .field("answers", &self.answers.len())
            .field("duration_hours", &self.duration_hours)
            .field("allow_multiselect", &self.allow_multiselect)
            .finish()
    }
}

/// `poll_vote` (client to server): the sender's whole selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PollVote {
    /// The poll's message.
    pub message_id: MessageId,
    /// The answers picked; none removes the vote.
    pub answer_ids: Vec<i64>,
}

impl ClientPayload for PollVote {
    const TYPE: ClientMsgType = ClientMsgType::PollVote;
}

/// `poll_end` (client to server): ends a poll now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PollEnd {
    /// The poll's message.
    pub message_id: MessageId,
}

impl ClientPayload for PollEnd {
    const TYPE: ClientMsgType = ClientMsgType::PollEnd;
}

/// One answer of a poll.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct PollAnswer {
    /// 1 to n in creation order.
    pub answer_id: i64,
    /// Its text.
    pub text: String,
    /// A Unicode emoji or a `:shortcode:`.
    #[serde(default)]
    pub emoji: Option<String>,
}

/// Where a poll's votes stand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PollResults {
    /// Rises by one on every vote change and on the end.
    pub version: u64,
    /// Distinct voters.
    pub total_voters: u64,
    /// Every answer's count.
    pub counts: Vec<PollCount>,
    /// The reader's own answers (always empty on a live frame, which all
    /// readers share).
    #[serde(default)]
    pub me: Vec<i64>,
}

/// The `poll` block of a poll message (protocol.md, `chat_message`).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct MessagePoll {
    /// The question.
    pub question: String,
    /// The answers, in creation order.
    pub answers: Vec<PollAnswer>,
    /// A voter may pick several.
    #[serde(default)]
    pub allow_multiselect: bool,
    /// When voting closes by itself.
    pub expires_at: Timestamp,
    /// Voting is closed.
    #[serde(default)]
    pub ended: bool,
    /// Where the votes stand.
    #[serde(default)]
    pub results: PollResults,
}

impl fmt::Debug for PollAnswer {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PollAnswer")
            .field("answer_id", &self.answer_id)
            .field("text_len", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for MessagePoll {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessagePoll")
            .field("question_len", &self.question.len())
            .field("answers", &self.answers.len())
            .field("ended", &self.ended)
            .field("results", &self.results)
            .finish_non_exhaustive()
    }
}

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
