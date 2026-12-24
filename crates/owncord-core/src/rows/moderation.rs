//! Counters that tell a moderation queue it is out of date.

use owncord_proto::payloads::JoinAlarm;

/// How often each part may have changed in this session. A frame missed
/// while the connection was away counts too: every connection moves all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModerationChanges {
    /// The report queue.
    pub reports: u64,
    /// The appeal queue.
    pub appeals: u64,
    /// What moderators did to the user's account, and the user's appeals.
    pub own: u64,
    /// The alarms so far: a second one may carry the same numbers.
    pub alarms: u64,
    /// The last alarm about many new accounts.
    pub alarm: Option<JoinAlarm>,
}
