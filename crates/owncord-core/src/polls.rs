// The caps, the percent, winner and countdown rules follow J3vb/OwnCord
// (AGPL-3.0) Client/src/features/messaging/pollModel.ts.
//! Polls (protocol.md "poll_create" to "poll_update"): what a poll message
//! shows, how its votes move, and the draft of a new one.
//!
//! Two commits can be sent out of order, so `version` decides: the counts
//! follow the highest version seen, and the viewer's own answers the highest
//! version that says anything about them. A poll that ended never reopens.

use std::fmt;

use owncord_proto::payloads::{
    MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS, MAX_POLL_QUESTION_CHARS, MIN_POLL_ANSWERS,
    NewPollAnswer, POLL_HOURS,
};

pub use crate::rows::{PollAnswerRow, PollRow, TimeLeft};
use owncord_proto::{ChannelId, ClientMessageId, MessageId};

/// What the user asked to do about polls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollAction {
    /// Post one.
    Create {
        /// The channel, thread or DM.
        channel: ChannelId,
        /// Its id, kept for a retry (see
        /// [`crate::SessionCommand::NewMessageId`]).
        id: ClientMessageId,
        /// The poll.
        draft: PollDraft,
    },
    /// Set the viewer's whole selection; none removes the vote.
    Vote {
        /// The poll's message.
        message: MessageId,
        /// The answers.
        answers: Vec<i64>,
    },
    /// End it now.
    End {
        /// The poll's message.
        message: MessageId,
    },
}

/// A poll being written. An answer without text is left out.
#[derive(Clone, PartialEq, Eq)]
pub struct PollDraft {
    /// The question.
    pub question: String,
    /// The answers with their emoji, which may be empty.
    pub answers: Vec<(String, String)>,
    /// One of [`POLL_HOURS`].
    pub hours: u32,
    /// A voter may pick several answers.
    pub multi: bool,
}

impl fmt::Debug for PollDraft {
    /// Never the texts (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PollDraft")
            .field("answers", &self.answers.len())
            .field("hours", &self.hours)
            .field("multi", &self.multi)
            .finish_non_exhaustive()
    }
}

/// Why a draft cannot be posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollProblem {
    /// No question.
    NoQuestion,
    /// The question is over [`MAX_POLL_QUESTION_CHARS`].
    LongQuestion,
    /// Fewer than [`MIN_POLL_ANSWERS`] answers.
    FewAnswers,
    /// An answer is over [`MAX_POLL_ANSWER_CHARS`].
    LongAnswer,
    /// A line break or a control character.
    Control,
}

impl PollDraft {
    /// The first thing that stops it from being posted.
    pub fn problem(&self) -> Option<PollProblem> {
        let question = self.question.trim();
        let filled = || self.answers.iter().filter(|(t, _)| !t.trim().is_empty());
        let long = |t: &str, max: usize| t.trim().chars().count() > max;
        if question.is_empty() {
            Some(PollProblem::NoQuestion)
        } else if long(question, MAX_POLL_QUESTION_CHARS) {
            Some(PollProblem::LongQuestion)
        } else if filled().count() < MIN_POLL_ANSWERS {
            Some(PollProblem::FewAnswers)
        } else if filled().any(|(t, _)| long(t, MAX_POLL_ANSWER_CHARS)) {
            Some(PollProblem::LongAnswer)
        } else if has_control(question)
            || filled().any(|(t, e)| has_control(t.trim()) || has_control(e))
        {
            Some(PollProblem::Control)
        } else {
            None
        }
    }

    /// Whether the server's limits let it through.
    pub(crate) fn is_valid(&self) -> bool {
        self.problem().is_none()
            && self.wire_answers().len() <= MAX_POLL_ANSWERS
            && POLL_HOURS.contains(&self.hours)
    }

    /// The answers as the frame carries them.
    pub(crate) fn wire_answers(&self) -> Vec<NewPollAnswer> {
        self.answers
            .iter()
            .filter(|(t, _)| !t.trim().is_empty())
            .map(|(text, emoji)| NewPollAnswer {
                text: text.trim().to_owned(),
                emoji: (!emoji.is_empty()).then(|| emoji.clone()),
            })
            .collect()
    }
}

/// A control character, or a line or paragraph separator.
fn has_control(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_leaves_blank_answers_out_and_names_its_first_problem() {
        let draft = |q: &str, a: &[&str]| PollDraft {
            question: q.into(),
            answers: a.iter().map(|t| ((*t).into(), String::new())).collect(),
            hours: 24,
            multi: false,
        };
        assert_eq!(
            draft(" ", &["a", "b"]).problem(),
            Some(PollProblem::NoQuestion)
        );
        assert_eq!(
            draft("q", &["a", " "]).problem(),
            Some(PollProblem::FewAnswers)
        );
        assert_eq!(
            draft(&"é".repeat(301), &["a", "b"]).problem(),
            Some(PollProblem::LongQuestion)
        );
        assert_eq!(
            draft("q", &["a", &"😀".repeat(56)]).problem(),
            Some(PollProblem::LongAnswer)
        );
        assert_eq!(
            draft("q", &["a\nb", "c"]).problem(),
            Some(PollProblem::Control)
        );
        let good = draft(" q ", &["a", "", " b "]);
        assert!(good.is_valid());
        let texts: Vec<String> = good.wire_answers().into_iter().map(|a| a.text).collect();
        assert_eq!(texts, ["a", "b"]);
    }
}
