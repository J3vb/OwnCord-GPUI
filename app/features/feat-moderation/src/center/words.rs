//! The words for filters, answers and refusals, beside the shared
//! [`owncord_ui::moderation_words`].

use gpui::{App, Entity, SharedString};
use owncord_client::downloads::shown_file_name;
use owncord_client::moderation::{
    Act, ActionKind, AppealFilter, Decision, EvidenceFile, ModerationError, QueueState,
    ReportFilter, ReportOutcome, VoiceHalf,
};
use owncord_client::types::{SessionId, UserId};
use owncord_ui::components::label_text;
use owncord_ui::moderation_words::state_key;
use owncord_ui::{Key, Text, UserText};
use owncord_viewmodel::{ViewModels, files, local_time, parse_server_time};

use crate::center::appeals::AppealWrite;
use crate::center::reports::ReportWrite;
use crate::member::timed_out;
use crate::parts::both_names;

/// "3 reports open or in review", for the filter in use.
pub fn report_count(filter: ReportFilter, count: usize) -> Text {
    let (many, one) = match filter {
        ReportFilter::Active => (Key::ModCountActive, Key::ModCountActiveOne),
        ReportFilter::Open => (Key::ModCountOpen, Key::ModCountOpenOne),
        ReportFilter::Assigned => (Key::ModCountAssigned, Key::ModCountAssignedOne),
        ReportFilter::Closed => (Key::ModCountClosed, Key::ModCountClosedOne),
    };
    counted(many, one, count)
}

/// The same for appeals.
pub fn appeal_count(filter: AppealFilter, count: usize) -> Text {
    let (many, one) = match filter {
        AppealFilter::Active => (Key::ModAppealCountActive, Key::ModAppealCountActiveOne),
        AppealFilter::Open => (Key::ModAppealCountOpen, Key::ModAppealCountOpenOne),
        AppealFilter::Assigned => (Key::ModAppealCountAssigned, Key::ModAppealCountAssignedOne),
        AppealFilter::Decided => (Key::ModAppealCountDecided, Key::ModAppealCountDecidedOne),
    };
    counted(many, one, count)
}

fn counted(many: Key, one: Key, count: usize) -> Text {
    Text::new(if count == 1 { one } else { many }).arg("count", count.to_string())
}

/// Where a report stands, with how it ended.
pub fn row_state_key(state: QueueState, outcome: ReportOutcome) -> Key {
    match (state, outcome) {
        (QueueState::Open | QueueState::Assigned, _) => state_key(state),
        (_, ReportOutcome::Actioned) => Key::ModRowActioned,
        (_, ReportOutcome::NoAction) => Key::ModRowNoAction,
        (_, ReportOutcome::Duplicate) => Key::ModRowDuplicate,
        (_, ReportOutcome::SubjectErased) => Key::ModRowErased,
        (_, ReportOutcome::Unknown) => state_key(state),
    }
}

/// What an overturn does to an action.
pub fn overturn_key(kind: ActionKind) -> Option<Key> {
    match kind {
        ActionKind::Warning => Some(Key::ModOverturnWarning),
        ActionKind::Timeout => Some(Key::ModOverturnTimeout),
        ActionKind::Removal => Some(Key::ModOverturnRemoval),
        ActionKind::Ban => Some(Key::ModOverturnBan),
        ActionKind::Kick | ActionKind::Unknown => None,
    }
}

/// What an overturn did to an action.
pub fn overturned_key(kind: ActionKind) -> Option<Key> {
    match kind {
        ActionKind::Warning => Some(Key::ModOverturnedWarning),
        ActionKind::Timeout => Some(Key::ModOverturnedTimeout),
        ActionKind::Removal => Some(Key::ModOverturnedRemoval),
        ActionKind::Ban => Some(Key::ModOverturnedBan),
        ActionKind::Kick | ActionKind::Unknown => None,
    }
}

/// The filters of the reports, in the order of the menu.
pub const REPORT_FILTERS: [(ReportFilter, Key); 4] = [
    (ReportFilter::Active, Key::ModFilterActive),
    (ReportFilter::Open, Key::ModFilterOpen),
    (ReportFilter::Assigned, Key::ModFilterAssigned),
    (ReportFilter::Closed, Key::ModFilterClosed),
];

/// The filters of the appeals, in the order of the menu.
pub const APPEAL_FILTERS: [(AppealFilter, Key); 4] = [
    (AppealFilter::Active, Key::ModFilterActive),
    (AppealFilter::Open, Key::ModFilterOpen),
    (AppealFilter::Assigned, Key::ModFilterAssigned),
    (AppealFilter::Decided, Key::ModFilterDecided),
];

/// A change to a report worked; `None` when the screen shows it already.
pub fn report_done(write: &ReportWrite, voice: Option<VoiceHalf>) -> Option<Text> {
    Some(Text::new(match write {
        ReportWrite::Take => Key::ModDoneTake,
        ReportWrite::Note(_) => Key::ModDoneNote,
        ReportWrite::Close(_) => Key::ModDoneClose,
        ReportWrite::Act(Act::Warn, _) => Key::ModDoneWarn,
        ReportWrite::Act(Act::TimeOut(seconds), _) => {
            return Some(timed_out(*seconds, voice.unwrap_or(VoiceHalf::NotMuted)));
        }
        ReportWrite::Act(Act::Remove, _) => Key::ModDoneRemove,
        ReportWrite::Act(Act::Kick, _) => Key::ModDoneKick,
        ReportWrite::Act(Act::Ban, _) => Key::ModDoneBan,
        ReportWrite::LiftTimeout(_) => Key::ModDoneLift,
        ReportWrite::Agree(_) => return None,
    }))
}

/// A change to a report did not work.
pub fn report_refused(write: &ReportWrite, e: ModerationError) -> Key {
    use ModerationError as E;
    match (write, e) {
        (ReportWrite::Take, E::Changed) => Key::ModRefusedTaken,
        (ReportWrite::Note(_), E::Changed) => Key::ModRefusedNote,
        (_, E::Changed) => Key::ModRefusedClose,
        (ReportWrite::LiftTimeout(_), E::Gone) => Key::ModRefusedLift,
        _ => refused(e),
    }
}

/// A change to an appeal worked.
pub fn appeal_done(write: &AppealWrite) -> Key {
    match write {
        AppealWrite::Take => Key::ModAppealDoneTake,
        AppealWrite::Decide(..) => Key::ModDoneDecide,
    }
}

/// A change to an appeal did not work.
pub fn appeal_refused(write: &AppealWrite, e: ModerationError) -> Key {
    match (write, e) {
        (AppealWrite::Take, ModerationError::Changed) => Key::ModAppealRefusedTaken,
        (AppealWrite::Decide(..), ModerationError::Changed) => Key::ModRefusedDecide,
        _ => refused(e),
    }
}

fn refused(e: ModerationError) -> Key {
    use ModerationError as E;
    match e {
        E::Forbidden => Key::ModRefusedAct,
        E::OwnCase => Key::ModRefusedOwn,
        E::AlreadyDeleted => Key::ModRefusedRemoved,
        E::NotReversed => Key::ModRefusedReversal,
        E::Invalid => Key::ModRefusedInvalid,
        E::RateLimited => Key::ModRefusedLimit,
        E::Unconfirmed => Key::ModUnconfirmed,
        _ => Key::ModRefusedFailed,
    }
}

/// How an appeal ended.
pub fn decision_key(decision: Decision) -> Key {
    match decision {
        Decision::Uphold => Key::ModUpheld,
        Decision::Overturn => Key::ModOverturned,
    }
}

/// Names and times as the server of one session shows them.
pub struct Names<'a> {
    /// The app's models.
    pub models: &'a Entity<ViewModels>,
    /// The server.
    pub session: SessionId,
    /// The user.
    pub me: Option<UserId>,
}

impl Names<'_> {
    /// `user` in a sentence: "You", their name, or that the account is gone.
    pub fn short(&self, user: Option<UserId>, cx: &App) -> SharedString {
        let Some(user) = user else {
            return Text::new(Key::ModErasedAccount).resolve();
        };
        if Some(user) == self.me {
            return Text::new(Key::ModYou).resolve();
        }
        self.known(user, cx)
            .map_or_else(unknown, |(name, _)| UserText::new(name).0)
    }

    /// `user` by the name everyone sees and the username, which nobody else
    /// can have; `listed` is the username the list gave for a user who is
    /// not in the member list.
    pub fn both(&self, user: Option<UserId>, listed: Option<&str>, cx: &App) -> SharedString {
        let Some(user) = user else {
            return Text::new(Key::ModErasedAccount).resolve();
        };
        match self.known(user, cx) {
            Some((name, username)) => both_names(&name, &username),
            None => listed.map_or_else(unknown, listed_name),
        }
    }

    fn known(&self, user: UserId, cx: &App) -> Option<(SharedString, SharedString)> {
        let models = self.models.read(cx);
        let member = models.members_of(self.session, cx)?.member(user)?;
        Some((
            member.row.name.to_string().into(),
            member.row.username.to_string().into(),
        ))
    }

    /// A time the server wrote ("14 Dec 2026, 14:34").
    pub fn time(&self, at: &str, cx: &App) -> SharedString {
        let models = self.models.read(cx);
        parse_server_time(at)
            .and_then(|unix| local_time(unix, models.tz()))
            .map(|local| models.times.read(cx).medium_date_time(local).into())
            .unwrap_or_default()
    }
}

/// A username from the list; it is empty when the account is gone.
pub fn listed_name(name: &str) -> SharedString {
    if name.is_empty() {
        unknown()
    } else {
        label_text(name)
    }
}

/// The name of a reported file, without what could hide its ending.
pub(crate) fn file_name(name: &str) -> SharedString {
    UserText::new(shown_file_name(name)).0
}

/// What the line about a file of the evidence says: its name, type and size.
pub(crate) fn file_line(f: &EvidenceFile) -> SharedString {
    let kind = if f.mime.is_empty() { "?" } else { &f.mime };
    Text::new(Key::ModEvidenceFile)
        .arg("name", file_name(&f.filename))
        .arg("type", label_text(kind))
        .arg("size", files::size_text(f.size))
        .resolve()
}

fn unknown() -> SharedString {
    Text::new(Key::ModUnknownAccount).resolve()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name reads as it is written, with the ending it has.
    #[test]
    fn a_file_of_the_evidence_is_named_without_direction_marks() {
        let line = file_line(&EvidenceFile {
            filename: "photo\u{202e}gnp.exe".into(),
            mime: "image/png\u{202e}".into(),
            size: 2048,
        });
        assert!(line.contains("photognp.exe") && line.contains("image/png"));
        assert!(!line.contains('\u{202e}'), "{line:?}");
    }
}
