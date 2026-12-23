//! The moderators' report and appeal queues over REST (OwnCord `docs/api.md`
//! "Reports and the moderation queue", "Moderator Actions", "Appeals").
//!
//! Everything here is private to moderators: each `Debug` prints ids and
//! states only, never a name, a reason, a note or a message (LOG-1).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use super::chat::Timestamp;
use super::moderation::QueueState;
use super::wire::Entries;
use crate::ids::{ChannelId, UserId, zero_as_none};

/// A `Debug` of the named fields; the rest is left out.
macro_rules! private_debug {
    ($($name:ident { $($field:ident),+ })+) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name))
                    $(.field(stringify!($field), &self.$field))+
                    .finish_non_exhaustive()
            }
        }
    )+};
}

/// What a report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTarget {
    /// A message.
    Message,
    /// A person.
    User,
    /// A file.
    Attachment,
    /// A newer target.
    #[serde(other)]
    Unknown,
}

/// Why it was reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportReason {
    /// Spam.
    Spam,
    /// Harassment.
    Harassment,
    /// Adult content in a channel without the label.
    NsfwUnlabelled,
    /// Illegal content.
    Illegal,
    /// Something else; the reporter's text says what.
    Other,
    /// A newer reason.
    #[serde(other)]
    Unknown,
}

/// How a report was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportOutcome {
    /// A moderator did something about it.
    Actioned,
    /// Nothing had to be done.
    NoAction,
    /// The same thing was reported already.
    Duplicate,
    /// The reported account was erased.
    SubjectErased,
    /// Not closed (`""`), or a newer outcome.
    #[serde(other)]
    Unknown,
}

/// A moderator action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// A warning the member has to acknowledge.
    Warning,
    /// The member cannot write, react or join voice for a while.
    Timeout,
    /// A message was deleted.
    Removal,
    /// The member was signed out everywhere.
    Kick,
    /// The member is banned.
    Ban,
    /// A newer kind, or none (an erased action).
    #[serde(other)]
    Unknown,
}

/// One row of `GET /api/v1/moderation/queue`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ReportRow {
    /// The opaque public id.
    pub id: String,
    /// The reporter's username; `""` when the account is gone.
    pub reporter_name: String,
    /// The reported person's username; `""` when the account is gone.
    pub subject_name: String,
    /// What is reported.
    pub target_type: ReportTarget,
    /// Why.
    pub reason: ReportReason,
    /// Where it stands.
    pub state: QueueState,
    /// Who took it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub assignee_id: Option<UserId>,
    /// How it ended.
    pub outcome: ReportOutcome,
    /// When it was sent.
    pub created_at: Timestamp,
}

/// A file named in the evidence: never its id, so nothing can fetch it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct EvidenceFile {
    /// The file name.
    pub filename: String,
    /// The media type; `""` when unknown.
    #[serde(default)]
    pub mime: String,
    /// Its size in bytes.
    #[serde(default)]
    pub size: u64,
}

/// One message as it was when the report was sent.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct EvidenceRow {
    /// 0 for the reported message, negative before it, positive after it.
    pub seq: i64,
    /// Who wrote it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub author_id: Option<UserId>,
    /// The text.
    pub content: String,
    /// The files it had.
    #[serde(default, deserialize_with = "files")]
    pub attachments: Vec<EvidenceFile>,
    /// When the copy was made.
    pub captured_at: Timestamp,
}

/// The files column: JSON inside a string. Text that is not a list of files
/// reads as none, so the message itself is still shown.
fn files<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<EvidenceFile>, D::Error> {
    let raw = Option::<String>::deserialize(d)?.unwrap_or_default();
    Ok(serde_json::from_str::<Entries<EvidenceFile>>(&raw)
        .map(|files| files.to_vec())
        .unwrap_or_default())
}

/// An internal note; only moderators see it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ReportNote {
    /// Who wrote it; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub author_id: Option<UserId>,
    /// The text.
    pub body: String,
    /// When.
    pub created_at: Timestamp,
}

/// A step in a report's own history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportStep {
    /// It was sent.
    Created,
    /// A moderator took it.
    Assigned,
    /// A note was added.
    Noted,
    /// It was closed.
    Closed,
    /// A newer step.
    #[serde(other)]
    Unknown,
}

/// One step of the history.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ReportEvent {
    /// Who did it; `None` for the server or an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub actor_id: Option<UserId>,
    /// What.
    pub action: ReportStep,
    /// The reason word (sent), the state word or the outcome word (closed).
    #[serde(default)]
    pub detail: String,
    /// When.
    pub created_at: Timestamp,
}

/// A moderator action, as the ledger keeps it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ActionRow {
    /// The ledger id.
    pub id: i64,
    /// What was done.
    pub kind: ActionKind,
    /// Who did it; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub actor_id: Option<UserId>,
    /// The reason the member was given.
    #[serde(default)]
    pub reason: String,
    /// When.
    pub created_at: Timestamp,
    /// A timeout's or ban's end.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
    /// When a warning was acknowledged.
    #[serde(default)]
    pub acknowledged_at: Option<Timestamp>,
    /// When it was taken back.
    #[serde(default)]
    pub lifted_at: Option<Timestamp>,
}

/// Why the evidence is not in the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EvidenceWithheld {
    /// The channel is labelled for adults and the reader has not agreed to
    /// see it.
    #[serde(rename = "NSFW_ACKNOWLEDGEMENT_REQUIRED")]
    Consent,
    /// The channel is gone, or a reason this build does not know.
    #[serde(other)]
    Unavailable,
}

/// `GET /api/v1/moderation/queue/{id}`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ReportDetail {
    /// The opaque public id.
    pub id: String,
    /// Who sent it; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub reporter_id: Option<UserId>,
    /// Who it is about; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub subject_id: Option<UserId>,
    /// What is reported.
    pub target_type: ReportTarget,
    /// The channel it came from.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub channel_id: Option<ChannelId>,
    /// Why.
    pub reason: ReportReason,
    /// What the reporter wrote.
    #[serde(default)]
    pub detail: String,
    /// Where it stands.
    pub state: QueueState,
    /// Who took it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub assignee_id: Option<UserId>,
    /// How it ended.
    pub outcome: ReportOutcome,
    /// When it was sent.
    pub created_at: Timestamp,
    /// When it was closed.
    #[serde(default)]
    pub closed_at: Option<Timestamp>,
    /// The messages; empty when withheld.
    #[serde(default)]
    pub evidence: Entries<EvidenceRow>,
    /// Why there is no evidence.
    #[serde(default)]
    pub evidence_withheld: Option<EvidenceWithheld>,
    /// The internal notes; always empty for the reporter.
    #[serde(default)]
    pub notes: Entries<ReportNote>,
    /// The history, oldest first.
    #[serde(default)]
    pub events: Entries<ReportEvent>,
    /// What moderators did with this report.
    #[serde(default)]
    pub actions: Entries<ActionRow>,
}

/// One row of `GET /api/v1/moderation/appeals`. The server also sends the
/// statement; it is not read here, so the list never holds it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct AppealRow {
    /// The opaque public id.
    pub id: String,
    /// Who appeals; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub appellant_id: Option<UserId>,
    /// Where it stands.
    pub state: QueueState,
    /// Who took it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub assignee_id: Option<UserId>,
    /// When it was sent.
    pub created_at: Timestamp,
}

/// `GET /api/v1/moderation/appeals/{id}`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct AppealDetail {
    /// The opaque public id.
    pub id: String,
    /// Who appeals; `None` for an erased account.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub appellant_id: Option<UserId>,
    /// Where it stands.
    pub state: QueueState,
    /// Who took it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub assignee_id: Option<UserId>,
    /// Who decided it.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub decided_by: Option<UserId>,
    /// The appellant's statement.
    pub body: String,
    /// What the appellant was told with the decision.
    #[serde(default)]
    pub decision_note: Option<String>,
    /// When it was sent.
    pub created_at: Timestamp,
    /// When it was decided.
    #[serde(default)]
    pub decided_at: Option<Timestamp>,
    /// The action it is about.
    pub action: ActionRow,
    /// The report the action was taken with, when the reader may open it.
    #[serde(default)]
    pub report_id: Option<String>,
}

private_debug! {
    ReportRow { id, state }
    EvidenceFile { size }
    EvidenceRow { seq, author_id }
    ReportNote { author_id }
    ReportEvent { actor_id, action }
    ActionRow { id, kind }
    ReportDetail { id, state }
    AppealRow { id, state }
    AppealDetail { id, state }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAIL: &str = r#"{"id":"9f1c","reporter_id":4,"subject_id":0,"target_type":"message",
        "target_ref":"1234","channel_id":7,"reason":"harassment","detail":"private words",
        "state":"assigned","assignee_id":2,"outcome":"","created_at":"2026-12-05 10:00:00",
        "updated_at":"2026-12-05 10:00:00",
        "evidence":[
            {"seq":0,"author_id":9,"content":"private words",
             "attachments":"[{\"id\":\"a\",\"filename\":\"x.png\",\"mime\":\"image/png\",\"size\":12},{\"size\":1}]",
             "captured_at":"2026-12-05 10:00:00"},
            {"seq":1,"author_id":0,"content":"","attachments":"broken","captured_at":"2026-12-05 10:00:00"}],
        "notes":[{"id":1,"author_id":2,"body":"private words","created_at":"2026-12-05 10:01:00"}],
        "events":[{"actor_id":0,"action":"created","detail":"harassment","created_at":"2026-12-05 10:00:00"},
                  {"actor_id":2,"action":"merged","detail":"","created_at":"2026-12-05 10:02:00"}],
        "actions":[{"id":3,"kind":"timeout","actor_id":2,"reason":"private words",
                    "created_at":"2026-12-05 10:03:00","expires_at":"2026-12-05 11:03:00"}]}"#;

    #[test]
    fn a_report_reads_its_files_and_steps_and_debug_hides_its_text() {
        let r: ReportDetail = serde_json::from_str(DETAIL).unwrap();
        assert_eq!((r.subject_id, r.outcome), (None, ReportOutcome::Unknown));
        let files: Vec<_> = r.evidence.iter().map(|e| e.attachments.len()).collect();
        assert_eq!(files, [1, 0], "a bad file is left out, bad text means none");
        assert_eq!(r.events[1].action, ReportStep::Unknown);
        assert_eq!(r.actions[0].kind, ActionKind::Timeout);
        let shown = format!("{r:?} {:?} {:?} {:?}", r.evidence, r.notes, r.actions);
        assert!(!shown.contains("private"), "{shown}");
    }

    #[test]
    fn withheld_evidence_says_why() {
        let read = |why: &str| serde_json::from_str::<EvidenceWithheld>(why).unwrap();
        assert_eq!(
            read(r#""NSFW_ACKNOWLEDGEMENT_REQUIRED""#),
            EvidenceWithheld::Consent
        );
        assert_eq!(
            read(r#""SOURCE_CHANNEL_UNAVAILABLE""#),
            EvidenceWithheld::Unavailable
        );
    }

    #[test]
    fn an_appeal_reads_with_and_without_a_decision() {
        let a: AppealDetail = serde_json::from_str(
            r#"{"id":"ab","action_id":42,"appellant_id":5,"state":"open","assignee_id":0,
                "created_at":"2026-12-05 10:00:00","decided_at":null,"body":"private words",
                "decided_by":0,"decision_note":"",
                "action":{"id":42,"kind":"warning","actor_id":2,"reason":"r","created_at":"2026-12-05 09:00:00"}}"#,
        )
        .unwrap();
        assert_eq!((a.assignee_id, a.decided_by), (None, None));
        assert!(a.decided_at.is_none() && a.report_id.is_none());
        assert!(!format!("{a:?}").contains("private"));
    }
}
