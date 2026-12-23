//! The member's side of moderation: what was done to their account, their
//! appeals, and the reports they sent.
//!
//! The calls hold the transport and token their session had when they were
//! made, as [`crate::moderation`]'s; a refusal means the same there.

use owncord_core::search::query_encode;
use owncord_proto::payloads::{ReportReason, ReportTarget};
use owncord_proto::{MessageId, UserId};
use serde::Serialize;
use serde_json::json;

use crate::moderation::{Answer, Moderation, ModerationError};

pub use owncord_proto::payloads::{MyAppeal, MyReport, OwnAction, OwnAppealRef};

/// Longest text beside a report, in characters.
pub const MAX_REPORT_CHARS: usize = 2000;

/// The server reads no more of an appeal request, in bytes.
const MAX_APPEAL_BYTES: usize = 8192;

/// The reasons a report can have, in the order they are offered.
pub const REPORT_REASONS: [ReportReason; 5] = [
    ReportReason::Spam,
    ReportReason::Harassment,
    ReportReason::NsfwUnlabelled,
    ReportReason::Illegal,
    ReportReason::Other,
];

/// What a member reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// A message.
    Message(MessageId),
    /// A person.
    User(UserId),
    /// A file in a message.
    File(String),
}

#[derive(Serialize)]
struct ReportBody<'a> {
    target_type: ReportTarget,
    target_id: String,
    reason: ReportReason,
    detail: &'a str,
}

#[derive(Serialize)]
struct AppealBody<'a> {
    action_id: i64,
    body: &'a str,
}

/// Whether the server reads an appeal with `text` in full.
#[must_use]
pub fn appeal_fits(action: i64, text: &str) -> bool {
    let body = AppealBody {
        action_id: action,
        body: text,
    };
    serde_json::to_string(&body).is_ok_and(|json| json.len() <= MAX_APPEAL_BYTES)
}

/// The calls. [`Moderation`] is the production implementation; tests use a
/// fake.
pub trait StandingApi: Send + Sync + 'static {
    /// What moderators did to the user's account, newest first.
    fn history(&self) -> Answer<'_, Vec<OwnAction>>;
    /// The user has read warning `id`; [`ModerationError::Gone`] when that
    /// was known already.
    fn acknowledge(&self, id: i64) -> Answer<'_, ()>;
    /// The user's appeals, newest first.
    fn my_appeals(&self) -> Answer<'_, Vec<MyAppeal>>;
    /// Appeals action `id`; [`ModerationError::Changed`] when it was
    /// appealed before.
    fn appeal(&self, id: i64, text: String) -> Answer<'_, ()>;
    /// Takes an appeal back; [`ModerationError::Changed`] once decided.
    fn withdraw(&self, id: String) -> Answer<'_, ()>;
    /// The reports the user sent, newest first.
    fn my_reports(&self) -> Answer<'_, Vec<MyReport>>;
    /// Reports something to the moderators; [`ModerationError::Changed`]
    /// when the user has an open report about it.
    fn report(&self, what: Reported, reason: ReportReason, detail: String) -> Answer<'_, ()>;
}

impl StandingApi for Moderation {
    fn history(&self) -> Answer<'_, Vec<OwnAction>> {
        Box::pin(async move { self.list("history", "/api/v1/users/me/moderation").await })
    }

    fn acknowledge(&self, id: i64) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("/api/v1/users/me/notices/{id}/ack");
            self.post(&path, &json!({})).await.map(drop)
        })
    }

    fn my_appeals(&self) -> Answer<'_, Vec<MyAppeal>> {
        Box::pin(async move { self.list("own appeals", "/api/v1/appeals/mine").await })
    }

    fn appeal(&self, id: i64, text: String) -> Answer<'_, ()> {
        Box::pin(async move {
            if !appeal_fits(id, &text) {
                return Err(ModerationError::Invalid);
            }
            let body = AppealBody {
                action_id: id,
                body: &text,
            };
            self.post("/api/v1/appeals/", &body).await.map(drop)
        })
    }

    fn withdraw(&self, id: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("/api/v1/appeals/{}/withdraw", query_encode(&id));
            self.post(&path, &json!({})).await.map(drop)
        })
    }

    fn my_reports(&self) -> Answer<'_, Vec<MyReport>> {
        Box::pin(async move { self.list("own reports", "/api/v1/reports/mine").await })
    }

    fn report(&self, what: Reported, reason: ReportReason, detail: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let (target_type, target_id) = match what {
                Reported::Message(id) => (ReportTarget::Message, id.to_string()),
                Reported::User(id) => (ReportTarget::User, id.to_string()),
                Reported::File(id) => (ReportTarget::Attachment, id),
            };
            let body = ReportBody {
                target_type,
                target_id,
                reason,
                detail: &detail,
            };
            self.post("/api/v1/reports/", &body).await.map(drop)
        })
    }
}
