//! The Moderation Center's calls: the report queue, the appeal queue and
//! what a moderator does with them.
//!
//! As [`crate::account`], the calls hold the transport and token their
//! session had when they were made. The server checks every right again; a
//! refusal is a [`ModerationError`], never a silent success.

use std::sync::Arc;
use std::time::Duration;

use owncord_core::search::query_encode;
use owncord_proto::payloads::Entries;
use owncord_proto::{ChannelId, RestErrorCode, UserId, decode_json};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::account::BoxFuture;

pub use owncord_proto::payloads::{
    ActionKind, ActionRow, AppealDetail, AppealRow, EvidenceFile, EvidenceRow, EvidenceWithheld,
    QueueState, ReportDetail, ReportEvent, ReportNote, ReportOutcome, ReportReason, ReportRow,
    ReportStep, ReportTarget,
};

/// Longest internal note the server takes.
pub const MAX_NOTE_CHARS: usize = 4_000;
/// Longest reason for an action.
pub const MAX_REASON_CHARS: usize = 500;
/// Longest note to the member with an appeal's decision.
pub const MAX_DECISION_CHARS: usize = 2_000;
/// The shortest and longest timeout, in seconds.
pub const TIMEOUT_SECONDS: std::ops::RangeInclusive<u32> = 60..=2_419_200;

const QUEUE: &str = "/api/v1/moderation/queue";
const APPEALS: &str = "/api/v1/moderation/appeals";

/// A moderation call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ModerationError {
    /// The user lacks the right, or does not outrank the member.
    #[error("not allowed")]
    Forbidden,
    /// The user is part of this case: they sent the report, took the
    /// appealed action, or it is their own appeal.
    #[error("the user is part of this case")]
    OwnCase,
    /// The report, appeal, member or timeout is not there (any more).
    #[error("not found")]
    Gone,
    /// It changed since it was read: taken by someone else, or closed.
    #[error("it changed meanwhile")]
    Changed,
    /// The message was deleted already.
    #[error("the message is deleted already")]
    AlreadyDeleted,
    /// The appeal could not be granted: the action could not be undone.
    #[error("the action could not be undone")]
    NotReversed,
    /// The server refused the text or the length.
    #[error("the server refused the values")]
    Invalid,
    /// Too many in a short time.
    #[error("too many requests")]
    RateLimited,
    /// Nothing was changed: the connection failed or a reply to a read was
    /// unusable.
    #[error("the request failed")]
    Failed,
    /// No usable answer came for a change the server may have made.
    #[error("the change may have been made")]
    Unconfirmed,
}

pub(crate) fn refused(changes: bool, e: &TransportError) -> ModerationError {
    use RestErrorCode as Code;
    if changes && e.may_have_been_carried_out() {
        return ModerationError::Unconfirmed;
    }
    // A status without one of the server's codes came from something in
    // front of it, and says nothing about the report.
    let TransportError::Http {
        status,
        api_code: Some(code),
    } = e
    else {
        return ModerationError::Failed;
    };
    match (*status, *code) {
        (403, Code::SelfReview) => ModerationError::OwnCase,
        (403, Code::Forbidden) => ModerationError::Forbidden,
        (404, Code::NotFound) => ModerationError::Gone,
        (409, Code::AlreadyDeleted) => ModerationError::AlreadyDeleted,
        (409, Code::ReversalFailed) => ModerationError::NotReversed,
        (409, _) => ModerationError::Changed,
        (400, _) => ModerationError::Invalid,
        (429, _) => ModerationError::RateLimited,
        _ => ModerationError::Failed,
    }
}

/// Which reports to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ReportFilter {
    /// Waiting and in review.
    #[default]
    Active,
    /// Waiting for a moderator.
    Open,
    /// Taken by a moderator.
    Assigned,
    /// Closed.
    Closed,
}

/// Which appeals to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppealFilter {
    /// Waiting and in review.
    #[default]
    Active,
    /// Waiting for a moderator.
    Open,
    /// Taken by a moderator.
    Assigned,
    /// Decided.
    Decided,
}

fn list_path(base: &str, state: Option<&str>) -> String {
    state.map_or_else(|| base.to_owned(), |s| format!("{base}?state={s}"))
}

impl ReportFilter {
    fn path(self) -> String {
        let state = match self {
            Self::Active => None,
            Self::Open => Some("open"),
            Self::Assigned => Some("assigned"),
            Self::Closed => Some("closed"),
        };
        list_path(QUEUE, state)
    }
}

impl AppealFilter {
    fn path(self) -> String {
        let state = match self {
            Self::Active => None,
            Self::Open => Some("open"),
            Self::Assigned => Some("assigned"),
            Self::Decided => Some("decided"),
        };
        list_path(APPEALS, state)
    }
}

/// How the user closes a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Something was done about it.
    Actioned,
    /// Nothing had to be done.
    NoAction,
    /// It was reported already.
    Duplicate,
}

impl Outcome {
    fn wire(self) -> ReportOutcome {
        match self {
            Self::Actioned => ReportOutcome::Actioned,
            Self::NoAction => ReportOutcome::NoAction,
            Self::Duplicate => ReportOutcome::Duplicate,
        }
    }
}

/// What a moderator does with a report.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Warns the reported member.
    Warn,
    /// Times them out for this many seconds ([`TIMEOUT_SECONDS`]).
    TimeOut(u32),
    /// Deletes the reported message.
    Remove,
    /// Signs them out everywhere.
    Kick,
    /// Bans them.
    Ban,
}

impl Act {
    /// The kind the ledger keeps.
    #[must_use]
    pub fn kind(self) -> ActionKind {
        match self {
            Self::Warn => ActionKind::Warning,
            Self::TimeOut(_) => ActionKind::Timeout,
            Self::Remove => ActionKind::Removal,
            Self::Kick => ActionKind::Kick,
            Self::Ban => ActionKind::Ban,
        }
    }
}

impl std::fmt::Debug for Act {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.kind().fmt(f)
    }
}

#[derive(Serialize)]
struct ActBody<'a> {
    kind: ActionKind,
    reason: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_seconds: Option<u32>,
}

/// Whether a timeout also silenced the member's microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceHalf {
    /// They are in a call here and muted now.
    Muted,
    /// They are not in a call the user may mute them in.
    NotMuted,
}

/// How an appeal is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// The action stays.
    Uphold,
    /// The action is undone.
    Overturn,
}

/// A moderation call's answer.
pub type Answer<'a, T> = BoxFuture<'a, Result<T, ModerationError>>;

/// The calls. [`Moderation`] is the production implementation; tests use a
/// fake.
pub trait ModerationApi: Send + Sync + 'static {
    /// The reports, newest first; never one about the user.
    fn reports(&self, filter: ReportFilter) -> Answer<'_, Vec<ReportRow>>;
    /// One report with its evidence, notes and history.
    fn report(&self, id: String) -> Answer<'_, ReportDetail>;
    /// Takes a report: the user handles it.
    fn take_report(&self, id: String) -> Answer<'_, ()>;
    /// Adds an internal note.
    fn add_note(&self, id: String, text: String) -> Answer<'_, ()>;
    /// Closes a report for good.
    fn close_report(&self, id: String, outcome: Outcome) -> Answer<'_, ()>;
    /// Acts on what the report is about; a timeout says how its voice half
    /// went.
    fn act(&self, id: String, act: Act, reason: String) -> Answer<'_, Option<VoiceHalf>>;
    /// Ends `user`'s timeout early; [`ModerationError::Gone`] without one.
    fn lift_timeout(&self, user: UserId) -> Answer<'_, ()>;
    /// The user agrees to see content of `channel`, labelled for adults.
    fn agree_to_channel(&self, channel: ChannelId) -> Answer<'_, ()>;
    /// The appeals; never the user's own.
    fn appeals(&self, filter: AppealFilter) -> Answer<'_, Vec<AppealRow>>;
    /// One appeal and the action it is about.
    fn appeal(&self, id: String) -> Answer<'_, AppealDetail>;
    /// Takes an appeal.
    fn take_appeal(&self, id: String) -> Answer<'_, ()>;
    /// Decides an appeal; the member is told `note`.
    fn decide_appeal(&self, id: String, decision: Decision, note: String) -> Answer<'_, ()>;
}

/// The calls over a session's transport and token.
pub struct Moderation {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for Moderation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Moderation { token: [redacted] }")
    }
}

pub(crate) fn decode<T: DeserializeOwned>(what: &str, body: &[u8]) -> Option<T> {
    decode_json(what, std::str::from_utf8(body).ok()?).ok()
}

impl Moderation {
    /// The calls of the account `token` signs in.
    #[must_use]
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    pub(crate) async fn read<T: DeserializeOwned>(
        &self,
        what: &str,
        path: &str,
    ) -> Result<T, ModerationError> {
        let body = (self.transport)
            .get(path, Some(&self.token), None)
            .await
            .map_err(|e| refused(false, &e))?;
        decode(what, &body).ok_or(ModerationError::Failed)
    }

    /// A list; a row this build cannot read is left out.
    pub(crate) async fn list<T: DeserializeOwned + Clone>(
        &self,
        what: &str,
        path: &str,
    ) -> Result<Vec<T>, ModerationError> {
        let rows: Entries<T> = self.read(what, path).await?;
        if rows.skipped() > 0 {
            tracing::warn!(what, skipped = rows.skipped(), "rows could not be read");
        }
        Ok(rows.to_vec())
    }

    pub(crate) async fn post<B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Vec<u8>, ModerationError> {
        (self.transport)
            .post_json(path, body, Some(&self.token), None)
            .await
            .map_err(|e| refused(true, &e))
    }

    pub(crate) async fn put<B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<(), ModerationError> {
        (self.transport)
            .put_json(path, body, Some(&self.token), None)
            .await
            .map(drop)
            .map_err(|e| refused(true, &e))
    }

    pub(crate) async fn patch<B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Vec<u8>, ModerationError> {
        (self.transport)
            .patch_json(path, body, Some(&self.token), None)
            .await
            .map_err(|e| refused(true, &e))
    }

    /// [`Self::patch`] with its own time limit, for a change the server takes
    /// long over.
    pub(crate) async fn patch_within<B: Serialize>(
        &self,
        path: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<Vec<u8>, ModerationError> {
        (self.transport)
            .patch_json_within(path, body, Some(&self.token), timeout)
            .await
            .map_err(|e| refused(true, &e))
    }

    pub(crate) async fn delete(&self, path: &str) -> Result<(), ModerationError> {
        (self.transport)
            .delete(path, Some(&self.token), None)
            .await
            .map(drop)
            .map_err(|e| refused(true, &e))
    }
}

fn one(base: &str, id: &str) -> String {
    format!("{base}/{}", query_encode(id))
}

impl ModerationApi for Moderation {
    fn reports(&self, filter: ReportFilter) -> Answer<'_, Vec<ReportRow>> {
        Box::pin(async move { self.list("reports", &filter.path()).await })
    }

    fn report(&self, id: String) -> Answer<'_, ReportDetail> {
        Box::pin(async move { self.read("report", &one(QUEUE, &id)).await })
    }

    fn take_report(&self, id: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{}/assign", one(QUEUE, &id));
            self.post(&path, &json!({})).await.map(drop)
        })
    }

    fn add_note(&self, id: String, text: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{}/notes", one(QUEUE, &id));
            self.post(&path, &json!({ "body": text })).await.map(drop)
        })
    }

    fn close_report(&self, id: String, outcome: Outcome) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{}/close", one(QUEUE, &id));
            let body = json!({ "outcome": outcome.wire() });
            self.post(&path, &body).await.map(drop)
        })
    }

    fn act(&self, id: String, act: Act, reason: String) -> Answer<'_, Option<VoiceHalf>> {
        Box::pin(async move {
            let duration_seconds = match act {
                Act::TimeOut(seconds) => Some(seconds),
                _ => None,
            };
            let body = ActBody {
                kind: act.kind(),
                reason: &reason,
                duration_seconds,
            };
            let path = format!("{}/act", one(QUEUE, &id));
            let answer = self.post(&path, &body).await?;
            Ok(duration_seconds.map(|_| voice_half(&answer)))
        })
    }

    fn lift_timeout(&self, user: UserId) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("/api/v1/moderation/users/{user}/untimeout");
            self.post(&path, &json!({})).await.map(drop)
        })
    }

    fn agree_to_channel(&self, channel: ChannelId) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("/api/v1/channels/{channel}/nsfw-acknowledgement");
            self.put(&path, &json!({})).await
        })
    }

    fn appeals(&self, filter: AppealFilter) -> Answer<'_, Vec<AppealRow>> {
        Box::pin(async move { self.list("appeals", &filter.path()).await })
    }

    fn appeal(&self, id: String) -> Answer<'_, AppealDetail> {
        Box::pin(async move { self.read("appeal", &one(APPEALS, &id)).await })
    }

    fn take_appeal(&self, id: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{}/assign", one(APPEALS, &id));
            self.post(&path, &json!({})).await.map(drop)
        })
    }

    fn decide_appeal(&self, id: String, decision: Decision, note: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let outcome = match decision {
                Decision::Uphold => "upheld",
                Decision::Overturn => "overturned",
            };
            let path = format!("{}/decide", one(APPEALS, &id));
            let body = json!({ "outcome": outcome, "note": note });
            self.post(&path, &body).await.map(drop)
        })
    }
}

/// The timeout stands whatever the answer says; muted only when it says so.
pub(crate) fn voice_half(answer: &[u8]) -> VoiceHalf {
    #[derive(serde::Deserialize)]
    struct Reply {
        #[serde(default)]
        voice: String,
    }
    match decode::<Reply>("timeout", answer) {
        Some(r) if r.voice == "applied" => VoiceHalf::Muted,
        _ => VoiceHalf::NotMuted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(status: u16, api_code: Option<RestErrorCode>) -> TransportError {
        TransportError::Http { status, api_code }
    }

    #[test]
    fn only_the_servers_own_answers_say_something_about_the_case() {
        use RestErrorCode as Code;
        for (status, code, means) in [
            (403, Code::Forbidden, ModerationError::Forbidden),
            (403, Code::SelfReview, ModerationError::OwnCase),
            (404, Code::NotFound, ModerationError::Gone),
            (409, Code::Conflict, ModerationError::Changed),
            (409, Code::AlreadyDeleted, ModerationError::AlreadyDeleted),
            (409, Code::ReversalFailed, ModerationError::NotReversed),
            (400, Code::BadRequest, ModerationError::Invalid),
            (429, Code::RateLimited, ModerationError::RateLimited),
        ] {
            assert_eq!(refused(true, &http(status, Some(code))), means);
        }
        assert_eq!(refused(true, &http(403, None)), ModerationError::Failed);
        assert_eq!(refused(false, &http(404, None)), ModerationError::Failed);
    }

    #[test]
    fn a_change_without_an_answer_may_have_been_made() {
        assert_eq!(
            refused(true, &http(502, None)),
            ModerationError::Unconfirmed
        );
        assert_eq!(refused(false, &http(502, None)), ModerationError::Failed);
        assert_eq!(
            refused(true, &TransportError::Closed),
            ModerationError::Unconfirmed
        );
        assert_eq!(refused(true, &TransportError::Dns), ModerationError::Failed);
    }

    #[test]
    fn a_timeout_is_muted_only_when_the_server_says_so() {
        assert_eq!(voice_half(br#"{"voice":"applied"}"#), VoiceHalf::Muted);
        for other in [&b"{\"voice\":\"skipped\"}"[..], b"{}", b""] {
            assert_eq!(voice_half(other), VoiceHalf::NotMuted);
        }
    }

    #[test]
    fn a_filter_names_its_state_and_an_id_is_encoded() {
        assert_eq!(ReportFilter::Active.path(), QUEUE);
        assert_eq!(
            AppealFilter::Decided.path(),
            "/api/v1/moderation/appeals?state=decided"
        );
        assert_eq!(one(QUEUE, "a/b"), "/api/v1/moderation/queue/a%2Fb");
    }
}
