//! The appeals tab: which appeals there are, and deciding the open one.

use gpui::{AnyElement, App, Context, Window};
use owncord_client::moderation::{
    Answer, AppealDetail, AppealFilter, AppealRow, Decision, ModerationApi, ModerationError,
    QueueState,
};
use owncord_client::types::UserId;
use owncord_ui::moderation_words::state_key;
use owncord_ui::{Key, Text};

use super::list::{Drafts, Line};
use super::queue::Said;
use super::words::{APPEAL_FILTERS, appeal_count, appeal_done, appeal_refused};
use super::{ModerationCenter, Tab};
use crate::center::queue::{Load, Source};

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

impl Drafts for Appeals {
    const FILTERS: &'static [(Self::Filter, Key)] = &APPEAL_FILTERS;
    const LIST_LOADING: Key = Key::ModAppealsLoading;
    const LIST_FAILED: Key = Key::ModAppealsFailed;
    const INTRO: Key = Key::ModAppealIntro;
    const DETAIL_LOADING: Key = Key::ModAppealLoading;
    const DETAIL_FAILED: Key = Key::ModAppealFailed;
    const OUTSIDE_LIST: Key = Key::ModOutsideAppeals;

    fn count(filter: AppealFilter, count: usize) -> Text {
        appeal_count(filter, count)
    }

    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line {
        let names = center.names();
        let from =
            Text::new(Key::ModAppealFrom).arg("name", names.both(row.appellant_id, None, cx));
        Line {
            id: row.id.clone(),
            title: from.resolve(),
            who: None,
            state: Text::new(state_key(row.state)).resolve(),
            time: Text::new(Key::ModRowFiled)
                .arg("date", names.time(&row.created_at.0, cx))
                .resolve(),
        }
    }

    fn say(said: &Said<Self>) -> Option<(Text, bool)> {
        Some(match said {
            Said::Done(write, ()) => (appeal_done(write).into(), true),
            Said::Refused(write, e) => (appeal_refused(write, *e).into(), false),
            Said::Gone => (Key::ModAppealGone.into(), false),
            Said::OwnCase => (Key::ModAppealOwn.into(), false),
        })
    }

    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement> {
        center.appeal(window, cx)
    }

    fn moved(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        center.decision = None;
        center.show_note(Tab::Appeals, window, cx);
        center.missing = None;
    }

    fn lock(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        let Some(queue) = &center.appeals else {
            return;
        };
        if let (Some(Load::Ready(a)), Some(me)) = (queue.read(cx).detail(), center.me) {
            let mine = standing(a, me) == Standing::Me;
            center.decision_note.set_locked(!mine, window, cx);
        }
    }

    fn takes_note(write: &AppealWrite) -> bool {
        matches!(write, AppealWrite::Decide(..))
    }

    fn sent(
        center: &mut ModerationCenter,
        write: &AppealWrite,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    ) {
        if Self::takes_note(write) {
            center.clear_note(Tab::Appeals, window, cx);
            Self::moved(center, window, cx);
        }
    }
}
