//! What the dialog says while its poll cannot be posted.

use owncord_client::types::{ActionOutcome, PollProblem, WsErrorCode};
use owncord_ui::errors::refusal;
use owncord_ui::{Key, Text};

/// The dialog's line for how a post ended, and whether sending the same
/// poll again can help; `None` when it was posted.
pub(super) fn outcome_error(outcome: Option<ActionOutcome>) -> Option<(Key, bool)> {
    Some(match outcome {
        Some(ActionOutcome::Done) => return None,
        Some(ActionOutcome::Refused(code)) => {
            let key = refusal(
                code,
                &[
                    (WsErrorCode::BadRequest, Key::PollRefused),
                    (WsErrorCode::Forbidden, Key::PollPostForbidden),
                    (WsErrorCode::RateLimited, Key::PollPostRateLimited),
                    (WsErrorCode::SlowMode, Key::PollPostSlowMode),
                    (WsErrorCode::TimedOut, Key::PollTimedOut),
                ],
                Key::PollPostFailed,
            );
            (key, false)
        }
        Some(ActionOutcome::Unconfirmed) => (Key::PollPostUnconfirmed, true),
        Some(ActionOutcome::NotSent) | None => (Key::ErrorNotConnected, true),
    })
}

/// "Answer 1" in the first empty field.
pub(super) fn answer_hint(at: usize) -> Text {
    Text::new(Key::PollAnswerHint).arg("n", (at + 1).to_string())
}

/// What is wrong that the empty fields do not show by themselves.
pub(super) fn problem_text(problem: PollProblem) -> Key {
    match problem {
        PollProblem::NoQuestion => Key::PollNoQuestion,
        PollProblem::FewAnswers => Key::PollFewAnswers,
        PollProblem::LongQuestion => Key::PollLongQuestion,
        PollProblem::LongAnswer => Key::PollLongAnswer,
        PollProblem::Control => Key::PollControl,
    }
}

#[cfg(test)]
mod tests {
    use super::super::options::duration;
    use super::*;
    use owncord_client::types::POLL_HOURS;

    #[test]
    fn a_failed_post_says_why_and_whether_sending_again_helps() {
        let refused = |c| Some(ActionOutcome::Refused(Some(c)));
        assert_eq!(outcome_error(Some(ActionOutcome::Done)), None);
        assert_eq!(
            outcome_error(refused(WsErrorCode::BadRequest)),
            Some((Key::PollRefused, false))
        );
        assert_eq!(
            outcome_error(Some(ActionOutcome::Unconfirmed)),
            Some((Key::PollPostUnconfirmed, true))
        );
        assert_eq!(outcome_error(None), Some((Key::ErrorNotConnected, true)));
        let words: Vec<_> = POLL_HOURS.map(|h| duration(h).resolve()).into();
        assert_eq!(
            words,
            [
                "1 hour", "4 hours", "8 hours", "24 hours", "3 days", "1 week"
            ]
        );
    }
}
