//! What a member sees of moderation about themselves and of their own
//! reports (OwnCord `docs/api.md` "Moderator Actions", "Appeals",
//! "Reports"). The server names no moderator and no reporter here. `Debug`
//! prints ids and states only, never a reason or a note (LOG-1).

use std::fmt;

use serde::Deserialize;

use super::chat::Timestamp;
use super::moderation::QueueState;
use super::moderation_queue::{ActionKind, ReportOutcome, ReportReason, ReportTarget};

/// The appeal against an action.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OwnAppealRef {
    /// The opaque public id.
    pub id: String,
    /// Where it stands.
    pub state: QueueState,
}

/// One row of `GET /api/v1/users/me/moderation`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct OwnAction {
    /// The ledger id, which an appeal and an acknowledgement name.
    pub id: i64,
    /// What was done.
    pub kind: ActionKind,
    /// The moderator's reason; may be empty.
    #[serde(default)]
    pub reason: String,
    /// When.
    pub created_at: Timestamp,
    /// When a timeout or ban ends.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
    /// When it was undone early.
    #[serde(default)]
    pub lifted_at: Option<Timestamp>,
    /// When the member acknowledged a warning.
    #[serde(default)]
    pub acknowledged_at: Option<Timestamp>,
    /// The member may appeal it.
    #[serde(default)]
    pub appealable: bool,
    /// The appeal against it.
    #[serde(default)]
    pub appeal: Option<OwnAppealRef>,
}

impl fmt::Debug for OwnAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnAction")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// One row of `GET /api/v1/appeals/mine`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct MyAppeal {
    /// The opaque public id.
    pub id: String,
    /// The action it is about; `Unknown` once that action is erased.
    pub action_kind: ActionKind,
    /// Where it stands.
    pub state: QueueState,
    /// What the moderators answered; `None` until decided.
    #[serde(default)]
    pub decision_note: Option<String>,
    /// When it was sent.
    pub created_at: Timestamp,
    /// When it was decided.
    #[serde(default)]
    pub decided_at: Option<Timestamp>,
}

impl fmt::Debug for MyAppeal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MyAppeal")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// One row of `GET /api/v1/reports/mine`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MyReport {
    /// The opaque public id.
    pub id: String,
    /// What was reported.
    pub target_type: ReportTarget,
    /// Why.
    pub reason: ReportReason,
    /// Where it stands.
    pub state: QueueState,
    /// How it ended.
    pub outcome: ReportOutcome,
    /// When it was sent.
    pub created_at: Timestamp,
    /// When it was closed.
    #[serde(default)]
    pub closed_at: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_read_and_print_no_text() {
        let rows: Vec<OwnAction> = serde_json::from_str(
            r#"[{"id":7,"kind":"warning","reason":"secret words","created_at":"2026-12-05 10:00:00",
                "expires_at":null,"lifted_at":null,"acknowledged_at":null,"appealable":false,
                "appeal":{"id":"x","state":"assigned"}},
               {"id":8,"kind":"brand_new","reason":"","created_at":"2026-12-05 10:00:00"}]"#,
        )
        .unwrap();
        assert_eq!(rows[0].appeal.as_ref().unwrap().state, QueueState::Assigned);
        assert_eq!(rows[1].kind, ActionKind::Unknown);
        assert!(!format!("{rows:?}").contains("secret"));
        // An erased action leaves its kind empty.
        let mine: MyAppeal = serde_json::from_str(
            r#"{"id":"x","action_kind":"","action_reason":"","action_created_at":"",
                "state":"upheld","decision_note":"private","created_at":"2026-12-05 10:00:00",
                "decided_at":"2026-12-06 10:00:00"}"#,
        )
        .unwrap();
        assert_eq!(mine.action_kind, ActionKind::Unknown);
        assert!(!format!("{mine:?}").contains("private"));
        let report: MyReport = serde_json::from_str(
            r#"{"id":"r","target_type":"user","reason":"spam","state":"open","outcome":"",
                "created_at":"2026-12-05 10:00:00","closed_at":null}"#,
        )
        .unwrap();
        assert_eq!(report.outcome, ReportOutcome::Unknown);
    }
}
