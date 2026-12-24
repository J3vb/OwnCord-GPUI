// The caps, the percent, winner and countdown rules follow J3vb/OwnCord
// (AGPL-3.0) Client/src/features/messaging/pollModel.ts.
//! What the viewer does with a poll (protocol.md "poll_create" to
//! "poll_update"): voting, ending, and the draft of a new one.

use crate::session::{ActionOutcome, Waits};
use crate::session::{Live, Task, random_bytes, write};
use owncord_proto::payloads::{
    MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS, MAX_POLL_QUESTION_CHARS, MIN_POLL_ANSWERS,
    NewPollAnswer, POLL_HOURS, PollCreate, PollCreateOk, PollEnd, PollEndOk, PollUpdate, PollVote,
    PollVoteOk,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId};
use std::fmt;
use tokio::sync::oneshot;
use tokio::time::Instant;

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

impl Task {
    pub(in crate::session) fn poll_act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        action: PollAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let Some(live) = live.filter(|_| self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        let sent = match action {
            PollAction::Create { channel, id, draft } => {
                draft.is_valid() && {
                    let frame = PollCreate {
                        client_message_id: id,
                        channel_id: channel,
                        question: draft.question.trim().to_owned(),
                        answers: draft.wire_answers(),
                        duration_hours: draft.hours,
                        allow_multiselect: draft.multi,
                    };
                    write(live, Some(request), &frame)
                }
            }
            PollAction::Vote { message, answers } => {
                let frame = PollVote {
                    message_id: message,
                    answer_ids: answers,
                };
                write(live, Some(request), &frame)
            }
            PollAction::End { message } => {
                let frame = PollEnd {
                    message_id: message,
                };
                write(live, Some(request), &frame)
            }
        };
        if sent {
            self.actions
                .add(request, Waits::Reply, Instant::now(), reply);
        } else {
            let _ = reply.send(ActionOutcome::NotSent);
        }
    }

    /// A new id for a message that is not kept in the outbox, on the
    /// server's clock: the server refuses one that looks too old.
    pub(in crate::session) fn new_message_id(&self) -> Option<ClientMessageId> {
        let floor = self.domain.capabilities().message_retry_floor_ms;
        ClientMessageId::new(self.server_now_ms().max(floor), random_bytes())
    }

    pub(in crate::session) fn on_poll_update(&mut self, u: &PollUpdate) {
        let d = self.domain.apply_poll_update(u);
        self.emit(d);
    }

    pub(in crate::session) fn on_poll_created(
        &mut self,
        ok: &PollCreateOk,
        request: Option<RequestId>,
    ) {
        // A poll counts for slow mode as any message does.
        if !ok.deduplicated {
            let d = self.domain.start_slow_mode(ok.channel_id, Instant::now());
            self.emit(d);
        }
        self.reply_arrived(request);
    }

    pub(in crate::session) fn on_poll_ended(&mut self, _: PollEndOk, request: Option<RequestId>) {
        self.reply_arrived(request);
    }

    /// The vote is stored: the row shows it before the caller hears so.
    pub(in crate::session) fn on_poll_voted(
        &mut self,
        ok: &PollVoteOk,
        request: Option<RequestId>,
    ) {
        let d = self.domain.apply_poll_vote_ok(ok);
        self.emit(d);
        self.reply_arrived(request);
    }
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
