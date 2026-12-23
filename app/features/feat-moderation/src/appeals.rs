//! The appeals tab: which appeals there are, and deciding the open one.

use owncord_client::moderation::{
    Answer, AppealDetail, AppealFilter, AppealRow, Decision, ModerationApi, ModerationError,
    QueueState,
};
use owncord_client::types::UserId;

use crate::queue::Source;

/// The appeals.
pub struct Appeals;

/// A change to an appeal.
#[derive(Clone, PartialEq, Eq)]
pub enum AppealWrite {
    /// Take it.
    Take,
    /// Decide it; the member reads the note.
    Decide(Decision, String),
}

impl Source for Appeals {
    type Filter = AppealFilter;
    type Row = AppealRow;
    type Detail = AppealDetail;
    type Write = AppealWrite;
    type Done = ();

    fn list(api: &dyn ModerationApi, filter: AppealFilter) -> Answer<'_, Vec<AppealRow>> {
        api.appeals(filter)
    }

    fn detail(api: &dyn ModerationApi, id: String) -> Answer<'_, AppealDetail> {
        api.appeal(id)
    }

    fn send(api: &dyn ModerationApi, id: String, write: AppealWrite) -> Answer<'_, ()> {
        match write {
            AppealWrite::Take => api.take_appeal(id),
            AppealWrite::Decide(decision, note) => api.decide_appeal(id, decision, note),
        }
    }

    fn id(row: &AppealRow) -> &str {
        &row.id
    }

    fn answers_only(write: &AppealWrite, error: ModerationError) -> bool {
        // An overturn needs what the action itself needed: the rank, and for
        // a ban its own right.
        matches!(write, AppealWrite::Decide(Decision::Overturn, _))
            && error == ModerationError::Forbidden
    }
}

/// Where an appeal stands for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Nobody took it yet.
    Nobody,
    /// The user took it.
    Me,
    /// Another moderator took it.
    Other,
    /// It was decided.
    Decided(Decision),
    /// The member took it back.
    Withdrawn,
    /// A state this build does not know.
    Unknown,
}

/// Where `appeal` stands when the user is `me`.
pub fn standing(appeal: &AppealDetail, me: UserId) -> Standing {
    match appeal.state {
        QueueState::Open | QueueState::Assigned => match appeal.assignee_id {
            None => Standing::Nobody,
            Some(who) if who == me => Standing::Me,
            Some(_) => Standing::Other,
        },
        QueueState::Upheld => Standing::Decided(Decision::Uphold),
        QueueState::Overturned => Standing::Decided(Decision::Overturn),
        QueueState::Withdrawn => Standing::Withdrawn,
        _ => Standing::Unknown,
    }
}
