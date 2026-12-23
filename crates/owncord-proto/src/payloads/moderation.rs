//! Moderation and plugin frames (protocol.md "Moderation Queue",
//! "Moderator Actions", "Appeals", the plugin rows of the delivery table).
//! Decoded for the contract; their reducers come with the moderation and
//! plugin features (section 5.5).

use std::fmt;

use serde::Deserialize;

use super::ServerPayload;
use super::chat::Timestamp;
use crate::ServerMsgType;
use crate::ids::{ChannelId, UserId};

/// A report's or appeal's state in `mod_queue`; one this build does not
/// know reads as `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    /// Filed, nobody assigned.
    Open,
    /// A moderator took it.
    Assigned,
    /// Report closed with action.
    Resolved,
    /// Report closed without action.
    Dismissed,
    /// Report closed because the reported account was erased.
    SubjectErased,
    /// Appeal refused.
    Upheld,
    /// Appeal granted.
    Overturned,
    /// Appeal withdrawn.
    Withdrawn,
    /// A newer state.
    #[serde(other)]
    Unknown,
}

/// `mod_queue` (to moderators, unsequenced): a report or appeal changed.
/// Exactly one of the two ids is set.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModQueue {
    /// The report's opaque public id.
    #[serde(default)]
    pub report_id: Option<String>,
    /// The appeal's opaque public id.
    #[serde(default)]
    pub appeal_id: Option<String>,
    /// Its new state.
    pub state: QueueState,
}

impl ServerPayload for ModQueue {
    const TYPE: ServerMsgType = ServerMsgType::ModQueue;
}

/// `join_alarm` (to moderators, unsequenced): many new accounts joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct JoinAlarm {
    /// New accounts in the window.
    pub count: u32,
    /// The window in minutes.
    pub minutes: u32,
    /// The alarm switched the automatic lockdown on.
    pub lockdown: bool,
}

impl ServerPayload for JoinAlarm {
    const TYPE: ServerMsgType = ServerMsgType::JoinAlarm;
}

/// What `mod_action` did to the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModActionKind {
    /// A warning.
    Warning,
    /// A timeout applied or lifted.
    Timeout,
    /// A newer kind.
    #[serde(other)]
    Unknown,
}

/// `mod_action` (to its live target, unsequenced): a warning, or a timeout
/// applied or lifted.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ModAction {
    /// The ledger id.
    pub id: i64,
    /// Warning or timeout.
    pub kind: ModActionKind,
    /// The moderator's reason (plain text).
    #[serde(default)]
    pub reason: String,
    /// End of an active timeout; `null` for a warning or a lifted timeout.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

impl fmt::Debug for ModAction {
    /// Ids and sizes only, never the reason (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModAction")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("reason_len", &self.reason.len())
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl ServerPayload for ModAction {
    const TYPE: ServerMsgType = ServerMsgType::ModAction;
}

/// `appeal_status` (to the appellant, unsequenced).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct AppealStatus {
    /// The appeal's opaque public id.
    pub id: String,
    /// Its new state.
    pub state: QueueState,
    /// The decision note; `null` until decided.
    #[serde(default)]
    pub decision_note: Option<String>,
}

impl fmt::Debug for AppealStatus {
    /// Ids and sizes only, never the note (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppealStatus")
            .field("state", &self.state)
            .field("note_len", &self.decision_note.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

impl ServerPayload for AppealStatus {
    const TYPE: ServerMsgType = ServerMsgType::AppealStatus;
}

/// `command_reply` (direct, ephemeral): a plugin's reply to the invoking
/// client only.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CommandReply {
    /// The reply text.
    pub text: String,
}

impl fmt::Debug for CommandReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandReply")
            .field("text_len", &self.text.len())
            .finish()
    }
}

impl ServerPayload for CommandReply {
    const TYPE: ServerMsgType = ServerMsgType::CommandReply;
}

/// `plugin_broadcast` (sequenced, to a channel): plugin output.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct PluginBroadcast {
    /// The channel.
    pub channel_id: ChannelId,
    /// Who ran the command.
    pub user_id: UserId,
    /// The command name.
    pub command: String,
    /// The output text.
    pub text: String,
}

impl fmt::Debug for PluginBroadcast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginBroadcast")
            .field("channel_id", &self.channel_id)
            .field("user_id", &self.user_id)
            .field("text_len", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl ServerPayload for PluginBroadcast {
    const TYPE: ServerMsgType = ServerMsgType::PluginBroadcast;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_samples_decode_and_debug_hides_text() {
        let a: JoinAlarm =
            serde_json::from_str(r#"{"count":12,"minutes":5,"lockdown":false}"#).unwrap();
        assert_eq!(a.count, 12);
        let q: ModQueue =
            serde_json::from_str(r#"{"report_id":"9f1c","state":"under_review"}"#).unwrap();
        assert_eq!(q.state, QueueState::Unknown);
        let r: CommandReply = serde_json::from_str(r#"{"text":"secret words"}"#).unwrap();
        assert!(!format!("{r:?}").contains("secret"));
        let b: PluginBroadcast = serde_json::from_str(
            r#"{"channel_id":3,"user_id":5,"command":"roll","text":"secret words"}"#,
        )
        .unwrap();
        assert!(!format!("{b:?}").contains("secret"));
    }
}
