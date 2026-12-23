//! The reports tab: which reports there are, and what may be done with the
//! open one.

use owncord_client::moderation::{
    Act, ActionKind, Answer, ModerationApi, ModerationError, Outcome, QueueState, ReportDetail,
    ReportFilter, ReportRow, ReportTarget, VoiceHalf,
};
use owncord_client::types::{ChannelId, UserId};
use owncord_viewmodel::parse_server_time;

use crate::queue::Source;

/// The reports.
pub struct Reports;

/// A change to a report.
#[derive(Clone, PartialEq, Eq)]
pub enum ReportWrite {
    /// Take it.
    Take,
    /// Add an internal note.
    Note(String),
    /// Close it.
    Close(Outcome),
    /// Act on what it is about, with a reason.
    Act(Act, String),
    /// End the member's timeout early.
    LiftTimeout(UserId),
    /// See the evidence from a channel labelled for adults.
    Agree(ChannelId),
}

impl Source for Reports {
    type Filter = ReportFilter;
    type Row = ReportRow;
    type Detail = ReportDetail;
    type Write = ReportWrite;
    type Done = Option<VoiceHalf>;

    fn list(api: &dyn ModerationApi, filter: ReportFilter) -> Answer<'_, Vec<ReportRow>> {
        api.reports(filter)
    }

    fn detail(api: &dyn ModerationApi, id: String) -> Answer<'_, ReportDetail> {
        api.report(id)
    }

    fn send(api: &dyn ModerationApi, id: String, write: ReportWrite) -> Answer<'_, Self::Done> {
        Box::pin(async move {
            match write {
                ReportWrite::Take => api.take_report(id).await,
                ReportWrite::Note(text) => api.add_note(id, text).await,
                ReportWrite::Close(outcome) => api.close_report(id, outcome).await,
                ReportWrite::Act(act, reason) => return api.act(id, act, reason).await,
                ReportWrite::LiftTimeout(user) => api.lift_timeout(user).await,
                ReportWrite::Agree(channel) => api.agree_to_channel(channel).await,
            }
            .map(|()| None)
        })
    }

    fn id(row: &ReportRow) -> &str {
        &row.id
    }

    fn answers_only(write: &ReportWrite, error: ModerationError) -> bool {
        match write {
            ReportWrite::Take | ReportWrite::Note(_) | ReportWrite::Close(_) => false,
            // Rank and the rights to kick, ban and delete are apart from the
            // right to moderate.
            ReportWrite::Act(..) => error == ModerationError::Forbidden,
            ReportWrite::LiftTimeout(_) | ReportWrite::Agree(_) => true,
        }
    }
}

/// Who may work on a report, as the user sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// It is closed, or in a state this build does not know.
    Closed,
    /// The user sent it, so somebody else handles it.
    OwnReport,
    /// Nobody took it yet.
    Nobody,
    /// The user took it.
    Me,
    /// Another moderator took it.
    Other,
}

/// Who may work on `report` when the user is `me`.
pub fn holder(report: &ReportDetail, me: UserId) -> Holder {
    if !matches!(report.state, QueueState::Open | QueueState::Assigned) {
        return Holder::Closed;
    }
    if report.reporter_id == Some(me) {
        return Holder::OwnReport;
    }
    match report.assignee_id {
        None => Holder::Nobody,
        Some(who) if who == me => Holder::Me,
        Some(_) => Holder::Other,
    }
}

/// The user's rights that decide which actions are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActRights {
    /// Delete messages of others.
    pub remove: bool,
    /// Sign members out.
    pub kick: bool,
    /// Ban members.
    pub ban: bool,
}

/// What may be done with a report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offers {
    /// The actions, mildest first. A timeout is here with no length.
    pub acts: Vec<ActionKind>,
    /// The reported message was removed already.
    pub removed: bool,
    /// The end of the timeout this report brought, while it runs.
    pub lift: Option<String>,
}

/// What `me` may do with `report` at `now` (Unix seconds). When the member it
/// is about stands `as_high` as `me`, the server lets only their message go.
pub fn offers(
    report: &ReportDetail,
    me: UserId,
    rights: ActRights,
    as_high: bool,
    now: i64,
) -> Offers {
    let holder = holder(report, me);
    if report.subject_id.is_none() || report.reporter_id == Some(me) {
        return Offers::default();
    }
    let lift = running_timeout(report, now)
        .filter(|_| !as_high && matches!(holder, Holder::Me | Holder::Closed))
        .map(ToOwned::to_owned);
    if holder != Holder::Me {
        return Offers {
            lift,
            ..Offers::default()
        };
    }
    let message = report.target_type == ReportTarget::Message;
    let removed = message && did(report, ActionKind::Removal);
    let above = !as_high;
    let acts = [
        (ActionKind::Warning, above),
        (ActionKind::Timeout, above),
        (ActionKind::Removal, message && rights.remove && !removed),
        (ActionKind::Kick, above && rights.kick),
        (ActionKind::Ban, above && rights.ban),
    ];
    Offers {
        acts: (acts.into_iter())
            .filter_map(|(kind, may)| may.then_some(kind))
            .collect(),
        removed,
        lift,
    }
}

fn did(report: &ReportDetail, kind: ActionKind) -> bool {
    report.actions.iter().any(|a| a.kind == kind)
}

/// The end of the newest timeout, unless it ended or was lifted. An end that
/// cannot be read counts as running: the server decides.
fn running_timeout(report: &ReportDetail, now: i64) -> Option<&str> {
    let last = (report.actions.iter())
        .filter(|a| a.kind == ActionKind::Timeout)
        .max_by_key(|a| a.id)?;
    let end = last.expires_at.as_ref()?.0.as_str();
    let over = parse_server_time(end).is_some_and(|at| at <= now);
    (last.lifted_at.is_none() && !over).then_some(end)
}
