// The caps, the percent, winner and countdown rules follow J3vb/OwnCord
// (AGPL-3.0) Client/src/features/messaging/pollModel.ts.
//! Polls (protocol.md "poll_create" to "poll_update"): what a poll message
//! shows, how its votes move, and the draft of a new one.
//!
//! Two commits can be sent out of order, so `version` decides: the counts
//! follow the highest version seen, and the viewer's own answers the highest
//! version that says anything about them. A poll that ended never reopens.

use std::fmt;
use std::sync::Arc;

use owncord_proto::payloads::{
    MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS, MAX_POLL_QUESTION_CHARS, MIN_POLL_ANSWERS,
    MessagePoll, NewPollAnswer, POLL_HOURS, PollCount, PollUpdate,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId};

/// One answer of a poll.
#[derive(Clone, PartialEq, Eq)]
pub struct PollAnswerRow {
    /// 1 to n in creation order.
    pub id: i64,
    /// Its text: plain, never markup.
    pub text: Arc<str>,
    /// A Unicode emoji or a `:shortcode:`.
    pub emoji: Option<Arc<str>>,
    /// Voters who picked it.
    pub count: u64,
    /// The viewer picked it.
    pub mine: bool,
}

/// The poll of a poll message.
#[derive(Clone, PartialEq, Eq)]
pub struct PollRow {
    /// The question: plain, never markup.
    pub question: Arc<str>,
    /// The answers, in creation order.
    pub answers: Arc<[PollAnswerRow]>,
    /// A voter may pick several.
    pub multi: bool,
    /// When voting closes by itself, in Unix milliseconds of the server's
    /// clock; `None` when the server's time cannot be read.
    pub expires_at_ms: Option<i64>,
    /// The server closed it.
    pub ended: bool,
    /// Distinct voters.
    pub voters: u64,
    /// The version the counts stand for.
    version: u64,
    /// The version the viewer's own answers stand for.
    mine_version: u64,
}

impl fmt::Debug for PollRow {
    /// Never the texts (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PollRow")
            .field("answers", &self.answers.len())
            .field("ended", &self.ended)
            .field("voters", &self.voters)
            .field("version", &self.version)
            .field("mine_version", &self.mine_version)
            .finish_non_exhaustive()
    }
}

/// What a poll's countdown says; the count is rounded up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLeft {
    /// A minute or less.
    UnderAMinute,
    /// Up to an hour.
    Minutes(u32),
    /// Up to a day.
    Hours(u32),
    /// More.
    Days(u32),
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

impl PollRow {
    /// The poll of a message as a page or a frame carries it.
    pub fn from_wire(p: &MessagePoll) -> Self {
        let r = &p.results;
        Self {
            question: Arc::from(p.question.as_str()),
            answers: p
                .answers
                .iter()
                .take(MAX_POLL_ANSWERS)
                .map(|a| PollAnswerRow {
                    id: a.answer_id,
                    text: Arc::from(a.text.as_str()),
                    emoji: (a.emoji.as_deref())
                        .filter(|e| !e.is_empty())
                        .map(Arc::from),
                    count: count_of(&r.counts, a.answer_id).unwrap_or(0),
                    mine: r.me.contains(&a.answer_id),
                })
                .collect(),
            multi: p.allow_multiselect,
            expires_at_ms: (p.expires_at.0.parse::<jiff::Timestamp>().ok())
                .map(jiff::Timestamp::as_millisecond),
            ended: p.ended,
            voters: r.total_voters,
            version: r.version,
            mine_version: r.version,
        }
    }

    /// The viewer has a vote in it.
    pub fn voted(&self) -> bool {
        self.answers.iter().any(|a| a.mine)
    }

    /// Voting is over at `now_ms`: the server closed it or its time is up.
    pub fn over(&self, now_ms: i64) -> bool {
        self.ended || self.expires_at_ms.is_some_and(|at| at <= now_ms)
    }

    /// Whole percent of the voters who picked `answer`.
    pub fn percent(&self, answer: &PollAnswerRow) -> u32 {
        if self.voters == 0 {
            return 0;
        }
        let share = (u128::from(answer.count) * 200 + u128::from(self.voters))
            / (u128::from(self.voters) * 2);
        u32::try_from(share.min(100)).unwrap_or(100)
    }

    /// The most votes an answer has; `None` while nobody voted.
    pub fn top_count(&self) -> Option<u64> {
        self.answers
            .iter()
            .map(|a| a.count)
            .max()
            .filter(|n| *n > 0)
    }

    /// How many answers have the most votes.
    pub fn winners(&self) -> usize {
        self.top_count().map_or(0, |top| {
            self.answers.iter().filter(|a| a.count == top).count()
        })
    }

    /// What the countdown says at `now_ms`; `None` once voting is over or
    /// when the end is not known.
    pub fn time_left(&self, now_ms: i64) -> Option<TimeLeft> {
        let left = self.left(now_ms)?;
        let up = |unit: i64| u32::try_from((left - 1) / unit + 1).unwrap_or(u32::MAX);
        Some(match left {
            l if l <= MINUTE => TimeLeft::UnderAMinute,
            l if l <= HOUR => TimeLeft::Minutes(up(MINUTE)),
            l if l <= DAY => TimeLeft::Hours(up(HOUR)),
            _ => TimeLeft::Days(up(DAY)),
        })
    }

    /// Milliseconds until [`Self::time_left`] changes, the end included;
    /// never below 1.
    pub fn next_change_ms(&self, now_ms: i64) -> Option<u64> {
        let left = self.left(now_ms)?;
        let unit = match left {
            l if l <= MINUTE => left,
            l if l <= HOUR => MINUTE,
            l if l <= DAY => HOUR,
            _ => DAY,
        };
        let wait = (left - 1) % unit + 1;
        u64::try_from(wait).ok()
    }

    fn left(&self, now_ms: i64) -> Option<i64> {
        if self.ended {
            return None;
        }
        let left = self.expires_at_ms?.saturating_sub(now_ms);
        (left > 0).then_some(left)
    }

    /// Applies `poll_update`, whose voter is the viewer when `mine`. A frame
    /// older than what is held changes nothing.
    pub(crate) fn update(&mut self, u: &PollUpdate, mine: bool) {
        if u.version > self.version {
            self.version = u.version;
            self.voters = u.total_voters;
            for a in Arc::make_mut(&mut self.answers) {
                if let Some(n) = count_of(&u.counts, a.id) {
                    a.count = n;
                }
            }
        }
        self.ended |= u.ended;
        if mine && let Some(ids) = &u.answer_ids {
            self.pick(u.version, ids);
        }
    }

    /// The viewer's own answers as of `version`.
    pub(crate) fn pick(&mut self, version: u64, ids: &[i64]) {
        if version < self.mine_version {
            return;
        }
        self.mine_version = version;
        for a in Arc::make_mut(&mut self.answers) {
            a.mine = ids.contains(&a.id);
        }
    }

    /// This row as just read, with what `held` (the same poll) knows better:
    /// a page read before a vote and applied after it takes nothing back.
    pub(crate) fn keep_newer(&mut self, held: &Self) {
        self.ended |= held.ended;
        let counts = held.version > self.version;
        let mine = held.mine_version > self.mine_version;
        if !counts && !mine {
            return;
        }
        for a in Arc::make_mut(&mut self.answers) {
            let Some(h) = held.answers.iter().find(|h| h.id == a.id) else {
                continue;
            };
            if counts {
                a.count = h.count;
            }
            if mine {
                a.mine = h.mine;
            }
        }
        if counts {
            self.version = held.version;
            self.voters = held.voters;
        }
        if mine {
            self.mine_version = held.mine_version;
        }
    }
}

fn count_of(counts: &[PollCount], id: i64) -> Option<u64> {
    counts.iter().find(|c| c.answer_id == id).map(|c| c.count)
}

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

    fn wire(version: u64, counts: &[u64], me: &[i64], ended: bool) -> MessagePoll {
        let ids = 1..=counts.len();
        serde_json::from_value(serde_json::json!({
            "question": "Lunch?",
            "answers": ids.map(|i| serde_json::json!({
                "answer_id": i, "text": format!("a{i}"), "emoji": null
            })).collect::<Vec<_>>(),
            "expires_at": "2026-12-23T12:00:00Z",
            "ended": ended,
            "results": {
                "version": version, "total_voters": counts.iter().sum::<u64>(), "me": me,
                "counts": counts.iter().enumerate().map(|(i, n)| serde_json::json!({
                    "answer_id": i + 1, "count": n
                })).collect::<Vec<_>>()
            }
        }))
        .unwrap()
    }

    fn update(version: u64, counts: &[u64], by: Option<&[i64]>) -> PollUpdate {
        serde_json::from_value(serde_json::json!({
            "channel_id": 1, "message_id": 9, "version": version,
            "total_voters": counts.iter().sum::<u64>(), "ended": false,
            "counts": counts.iter().enumerate().map(|(i, n)| serde_json::json!({
                "answer_id": i + 1, "count": n
            })).collect::<Vec<_>>(),
            "user_id": by.map(|_| 7), "answer_ids": by
        }))
        .unwrap()
    }

    fn state(p: &PollRow) -> (Vec<u64>, Vec<i64>) {
        (
            p.answers.iter().map(|a| a.count).collect(),
            p.answers.iter().filter(|a| a.mine).map(|a| a.id).collect(),
        )
    }

    #[test]
    fn an_older_frame_changes_nothing_and_a_newer_one_is_complete() {
        let mut p = PollRow::from_wire(&wire(0, &[0, 0], &[], false));
        p.update(&update(3, &[2, 1], None), false);
        p.update(&update(2, &[2, 0], None), false);
        assert_eq!(state(&p), (vec![2, 1], vec![]));
        // The viewer's own vote came late: its counts are old, but it is the
        // newest word on what they picked.
        p.update(&update(1, &[1, 0], Some(&[1])), true);
        assert_eq!(state(&p), (vec![2, 1], vec![1]));
        // Another's vote says nothing about the viewer's.
        p.update(&update(4, &[2, 2], Some(&[2])), false);
        assert_eq!(state(&p), (vec![2, 2], vec![1]));
        assert!(p.voted());
    }

    #[test]
    fn a_page_read_before_a_vote_takes_nothing_back() {
        let mut held = PollRow::from_wire(&wire(1, &[1, 0], &[], false));
        held.pick(2, &[2]);
        held.update(&update(2, &[1, 1], Some(&[2])), true);
        held.ended = true;
        let mut old = PollRow::from_wire(&wire(1, &[1, 0], &[], false));
        old.keep_newer(&held);
        assert_eq!(state(&old), (vec![1, 1], vec![2]));
        assert!(old.ended, "a poll never reopens");
        let mut newer = PollRow::from_wire(&wire(5, &[4, 0], &[1], true));
        newer.keep_newer(&held);
        assert_eq!(state(&newer), (vec![4, 0], vec![1]));
    }

    #[test]
    fn the_countdown_rounds_up_and_ends_at_the_end() {
        let p = PollRow::from_wire(&wire(0, &[0, 0], &[], false));
        let end = p.expires_at_ms.unwrap();
        let at = |left: i64| (p.time_left(end - left), p.next_change_ms(end - left));
        assert_eq!(at(MINUTE), (Some(TimeLeft::UnderAMinute), Some(60_000)));
        assert_eq!(at(MINUTE + 1), (Some(TimeLeft::Minutes(2)), Some(1)));
        assert_eq!(at(HOUR), (Some(TimeLeft::Minutes(60)), Some(60_000)));
        assert_eq!(at(90 * MINUTE), (Some(TimeLeft::Hours(2)), Some(1_800_000)));
        assert_eq!(at(7 * DAY).0, Some(TimeLeft::Days(7)));
        assert_eq!(at(0), (None, None));
        assert!(p.over(end) && !p.over(end - 1));
    }

    #[test]
    fn percents_are_of_the_voters_and_a_tie_has_two_winners() {
        let p = PollRow {
            voters: 3,
            ..PollRow::from_wire(&wire(1, &[2, 2, 0], &[], true))
        };
        let shares: Vec<u32> = p.answers.iter().map(|a| p.percent(a)).collect();
        assert_eq!(shares, [67, 67, 0]);
        assert_eq!((p.top_count(), p.winners()), (Some(2), 2));
        let none = PollRow::from_wire(&wire(0, &[0, 0], &[], true));
        assert_eq!((none.top_count(), none.winners()), (None, 0));
        assert_eq!(none.percent(&none.answers[0]), 0);
    }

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
