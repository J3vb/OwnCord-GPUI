//! The words for what the server sends about moderation, shared by the
//! Moderation Center, the settings and the report window.

use gpui::SharedString;
use owncord_client::moderation::{
    ActionKind, ModerationError, QueueState, ReportOutcome, ReportReason, ReportTarget,
};

use crate::text::{Key, Text};

/// What a report is about and why: "Message · Harassment".
#[must_use]
pub fn report_title(target: ReportTarget, reason: ReportReason) -> SharedString {
    let target = match target {
        ReportTarget::Message => Key::ModTargetMessage,
        ReportTarget::User => Key::ModTargetUser,
        ReportTarget::Attachment => Key::ModTargetFile,
        ReportTarget::Unknown => Key::ModTargetUnknown,
    };
    Text::new(Key::ModReportTitle)
        .arg("target", Text::new(target).resolve())
        .arg("reason", Text::new(reason_key(reason)).resolve())
        .resolve()
}

/// Why something was reported.
#[must_use]
pub fn reason_key(reason: ReportReason) -> Key {
    match reason {
        ReportReason::Spam => Key::ModReasonSpam,
        ReportReason::Harassment => Key::ModReasonHarassment,
        ReportReason::NsfwUnlabelled => Key::ModReasonAdult,
        ReportReason::Illegal => Key::ModReasonIllegal,
        ReportReason::Other | ReportReason::Unknown => Key::ModReasonOther,
    }
}

/// How a report ended.
#[must_use]
pub fn outcome_key(outcome: ReportOutcome) -> Key {
    match outcome {
        ReportOutcome::Actioned => Key::ModOutcomeActioned,
        ReportOutcome::NoAction => Key::ModOutcomeNoAction,
        ReportOutcome::Duplicate => Key::ModOutcomeDuplicate,
        ReportOutcome::SubjectErased => Key::ModOutcomeErased,
        ReportOutcome::Unknown => Key::ModStateClosed,
    }
}

/// Where an item stands, in a word.
#[must_use]
pub fn state_key(state: QueueState) -> Key {
    match state {
        QueueState::Open => Key::ModStateOpen,
        QueueState::Assigned => Key::ModStateAssigned,
        QueueState::Resolved | QueueState::Dismissed | QueueState::SubjectErased => {
            Key::ModStateClosed
        }
        QueueState::Upheld => Key::ModStateUpheld,
        QueueState::Overturned => Key::ModStateOverturned,
        QueueState::Withdrawn => Key::ModStateWithdrawn,
        QueueState::Unknown => Key::ModStateUnknown,
    }
}

/// A moderator action.
#[must_use]
pub fn kind_key(kind: ActionKind) -> Key {
    match kind {
        ActionKind::Warning => Key::ModKindWarning,
        ActionKind::Timeout => Key::ModKindTimeout,
        ActionKind::Removal => Key::ModKindRemoval,
        ActionKind::Kick => Key::ModKindKick,
        ActionKind::Ban => Key::ModKindBan,
        ActionKind::Unknown => Key::ModKindOther,
    }
}

/// Why an appeal was not sent.
#[must_use]
pub fn appeal_refused(e: ModerationError) -> Key {
    use ModerationError as E;
    match e {
        E::Changed => Key::StandAppealTwice,
        E::RateLimited => Key::StandAppealLimit,
        E::Gone | E::Forbidden => Key::StandAppealGone,
        E::Invalid => Key::StandAppealTooLong,
        E::Unconfirmed => Key::StandAppealUnconfirmed,
        _ => Key::StandAppealFailed,
    }
}

/// `text` as the server takes it: no control characters, so a line break is
/// a space.
#[must_use]
pub fn plain_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut broke = false;
    for c in text.trim().chars() {
        let control = c.is_control();
        if broke && (control || c == ' ') {
            continue;
        }
        broke = control;
        if !control {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_break_is_sent_as_one_space() {
        assert_eq!(plain_line("  a\r\n\tb \n c\n"), "a b c");
        assert_eq!(plain_line("\n\n"), "");
    }
}
