//! A poll in the chat (UI-99): the answers to pick with a Vote button, then
//! their results. Nothing moves before the server answers. What the viewer
//! picked but did not send lives in [`PollCards`], so it stays while the row
//! scrolls out and back.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/pollCard.ts`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{
    ActionOutcome, MAX_POLL_QUESTION_CHARS, MessageId, PollAction, PollAnswerRow, PollRow,
    SessionId, TimeLeft, WsErrorCode,
};
use owncord_ui::components::{emoji_or_text, label_text};
use owncord_ui::errors::refusal;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::streamer;
use owncord_ui::{Button, ButtonKind, ConfirmDialog, Key, Text, Theme, pressable};
use owncord_viewmodel::now_unix_ms;

use super::message_actions::Gates;
use super::messages::EMOJI_DECODE;
use super::rich::NameIndex;
use super::shell::ServerShell;

/// As wide as the current client's card.
const WIDTH: f32 = 420.;
/// Polls remembered; past it the ones with nothing on their way go.
const ROOM: usize = 200;

/// What one card remembers besides the poll.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Card {
    /// Picked, not sent yet.
    picked: Vec<i64>,
    /// Shows the results before voting.
    results: bool,
    /// A vote or the end is on its way.
    busy: bool,
    /// The server took the end; its counts follow.
    end_sent: bool,
    error: Option<Key>,
}

/// The cards the viewer touched, and how often one changed.
#[derive(Default)]
pub(crate) struct PollCards(HashMap<(SessionId, MessageId), Card>, pub(super) u64);

impl PollCards {
    fn get(&self, at: (SessionId, MessageId)) -> Card {
        self.0.get(&at).cloned().unwrap_or_default()
    }

    fn change(&mut self, at: (SessionId, MessageId), f: impl FnOnce(&mut Card)) {
        self.1 += 1;
        let full = self.0.len() >= ROOM && !self.0.contains_key(&at);
        self.0.retain(|_, c| !full || c.busy);
        f(self.0.entry(at).or_default());
    }
}

/// The card's line for how a vote or an end went; `None` when it worked.
fn outcome_error(outcome: Option<ActionOutcome>) -> Option<Key> {
    Some(match outcome {
        Some(ActionOutcome::Done) => return None,
        Some(ActionOutcome::Refused(code)) => refusal(
            code,
            &[
                (WsErrorCode::NotFound, Key::PollGone),
                (WsErrorCode::PollEnded, Key::PollHasEnded),
                (WsErrorCode::RateLimited, Key::PollRateLimited),
                (WsErrorCode::Forbidden, Key::PollForbidden),
                (WsErrorCode::TimedOut, Key::PollTimedOut),
            ],
            Key::PollFailed,
        ),
        Some(ActionOutcome::Unconfirmed) => Key::PollUnconfirmed,
        Some(ActionOutcome::NotSent) | None => Key::ErrorNotConnected,
    })
}

impl ServerShell {
    /// Picks an answer: the only one, or one more (and off again) when the
    /// poll takes several.
    fn pick_answer(
        &mut self,
        at: (SessionId, MessageId),
        answer: i64,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        self.polls.change(at, |c| {
            c.error = None;
            if !multi {
                c.picked = vec![answer];
            } else if let Some(i) = c.picked.iter().position(|a| *a == answer) {
                c.picked.remove(i);
            } else {
                c.picked.push(answer);
                c.picked.sort_unstable();
            }
        });
        cx.notify();
    }

    fn show_poll_results(
        &mut self,
        at: (SessionId, MessageId),
        show: bool,
        cx: &mut Context<Self>,
    ) {
        self.polls.change(at, |c| c.results = show);
        cx.notify();
    }

    fn poll_act(&mut self, at: (SessionId, MessageId), action: PollAction, cx: &mut Context<Self>) {
        if self.polls.get(at).busy {
            return;
        }
        let end = matches!(action, PollAction::End { .. });
        self.polls.change(at, |c| {
            c.busy = true;
            c.error = None;
        });
        let answer = self.chat.poll_action(at.0, action, cx);
        cx.spawn(async move |this, cx| {
            let error = outcome_error(answer.await);
            let done = this.update(cx, |s, cx| {
                s.polls.change(at, |c| {
                    c.busy = false;
                    c.error = error;
                    if error.is_none() {
                        c.picked.clear();
                        c.results = false;
                        c.end_sent |= end;
                    }
                });
                cx.notify();
            });
            drop(done);
        })
        .detach();
        cx.notify();
    }

    /// Asks before ending the poll `at` for everyone.
    fn ask_end_poll(
        &mut self,
        at: (SessionId, MessageId),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.entity().downgrade();
        ConfirmDialog::ask(
            &self.overlay,
            "end-poll",
            Text::new(Key::PollEndTitle),
            vec![Text::new(Key::PollEndBody)],
            Text::new(Key::PollEnd),
            ButtonKind::Danger,
            move |_, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.poll_act(at, PollAction::End { message: at.1 }, cx);
                }));
            },
            window,
            cx,
        );
    }
}

/// `one` for 1, else `many` with the number.
fn counted(n: u64, one: Key, many: Key) -> Text {
    if n == 1 {
        Text::new(one)
    } else {
        Text::new(many).arg("n", n.to_string())
    }
}

fn countdown(left: TimeLeft) -> Text {
    match left {
        TimeLeft::UnderAMinute => Text::new(Key::PollEndsSoon),
        TimeLeft::Minutes(n) => counted(n.into(), Key::PollEndsMinute, Key::PollEndsMinutes),
        TimeLeft::Hours(n) => counted(n.into(), Key::PollEndsHour, Key::PollEndsHours),
        TimeLeft::Days(n) => counted(n.into(), Key::PollEndsDay, Key::PollEndsDays),
    }
}

/// What the card needs besides the poll.
pub(super) struct Place<'a> {
    pub(super) session: SessionId,
    pub(super) message: MessageId,
    /// The row in its list.
    pub(super) ix: usize,
    pub(super) gates: &'a Gates,
    pub(super) shell: &'a WeakEntity<ServerShell>,
    pub(super) names: &'a NameIndex,
    pub(super) scale: f32,
}

/// The card, and how long until its countdown says something else.
pub(super) fn poll_card(
    poll: &Arc<PollRow>,
    place: &Place<'_>,
    cx: &App,
) -> (AnyElement, Option<Duration>) {
    let t = *Theme::of(cx);
    let at = (place.session, place.message);
    let card = place
        .shell
        .upgrade()
        .map(|s| s.read(cx).polls.get(at))
        .unwrap_or_default();
    let now = now_unix_ms();
    let over = poll.over(now);
    let results = over || poll.voted() || card.results;
    let may_vote = place.gates.can.react && place.gates.react_off.is_none();
    let hint = match (over, results) {
        (true, _) => Some(Key::PollFinal),
        (false, true) => None,
        (false, false) if poll.multi => Some(Key::PollHintMany),
        (false, false) => Some(Key::PollHintOne),
    };
    let answers = poll.answers.iter().map(|a| {
        if results {
            result(poll, a, over, place, cx)
        } else {
            choice(poll, a, &card, may_vote, place, cx)
        }
    });
    let ix = place.ix;
    let el = div()
        .debug_selector(move || format!("poll-{ix}"))
        .my(t.space.s1)
        .w_full()
        .max_w(px(WIDTH))
        .p(t.space.s4)
        .rounded(t.radius.md)
        .bg(t.colors.bg_tertiary)
        .border_1()
        .border_color(t.colors.border)
        .child(
            div()
                .text_size(t.text.md)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(streamer::one_line(
                    &poll.question,
                    MAX_POLL_QUESTION_CHARS,
                    cx,
                )),
        )
        .children(hint.map(|key| {
            div()
                .mt(px(2.))
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve())
        }))
        .child(
            div()
                .mt(t.space.s3)
                .flex()
                .flex_col()
                .gap(if results { t.space.s3 } else { px(6.) })
                .children(answers),
        )
        .child(foot(poll, &card, (over, now), may_vote, place, cx))
        .children(card.error.map(|key| {
            div()
                .debug_selector(move || format!("poll-error-{ix}"))
                .mt(t.space.s2)
                .text_size(t.text.xs)
                .text_color(t.colors.text_danger)
                .child(Text::new(key).resolve())
        }))
        .into_any_element();
    (el, poll.next_change_ms(now).map(Duration::from_millis))
}

/// An answer's emoji and text, as one line.
fn words(a: &PollAnswerRow, place: &Place<'_>, cx: &App) -> Vec<AnyElement> {
    let emoji = a.emoji.as_ref().map(|e| {
        let picture = place.names.picture_of(e, EMOJI_DECODE, place.scale, cx);
        div()
            .flex_none()
            .child(emoji_or_text(picture, label_text(e), px(18.)))
            .into_any_element()
    });
    let text = div().min_w_0().child(streamer::label(&a.text, cx));
    emoji.into_iter().chain([text.into_any_element()]).collect()
}

/// An answer to pick.
fn choice(
    poll: &PollRow,
    a: &PollAnswerRow,
    card: &Card,
    may_vote: bool,
    place: &Place<'_>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let picked = card.picked.contains(&a.id);
    let mark = match (poll.multi, picked) {
        (true, true) => icon(IconName::SquareCheck),
        (true, false) => icon(IconName::Square),
        (false, true) => icon(IconName::CircleDot),
        (false, false) => icon(IconName::Circle),
    };
    let mark_color = if picked {
        t.colors.accent_text
    } else {
        t.colors.text_muted
    };
    let (ix, id, multi) = (place.ix, a.id, poll.multi);
    let at = (place.session, place.message);
    let on = may_vote && !card.busy;
    let shell = place.shell.clone();
    let hover = t.colors.bg_hover;
    div()
        .id(ElementId::Name(format!("poll-choice-{ix}-{id}").into()))
        .debug_selector(move || format!("poll-choice-{ix}-{id}"))
        .flex()
        .items_center()
        .gap(t.space.s2)
        .px(t.space.s3)
        .py(px(7.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(if picked {
            t.colors.accent
        } else {
            t.colors.border
        })
        .bg(t.colors.bg_primary)
        .child(
            div()
                .flex_none()
                .text_color(mark_color)
                .child(mark.size(px(16.))),
        )
        .children(words(a, place, cx))
        .map(|d| {
            if !on {
                return d.opacity(0.6);
            }
            pressable(d, cx)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(move |_, _, cx| {
                    drop(shell.update(cx, |s, cx| s.pick_answer(at, id, multi, cx)));
                })
        })
        .into_any_element()
}

/// An answer with its share.
fn result(
    poll: &PollRow,
    a: &PollAnswerRow,
    over: bool,
    place: &Place<'_>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let (ix, id) = (place.ix, a.id);
    let percent = poll.percent(a);
    let won = over && poll.top_count() == Some(a.count);
    let crown = if poll.winners() > 1 {
        Key::PollTied
    } else {
        Key::PollWinner
    };
    let mine = a.mine.then(|| {
        div()
            .id(ElementId::Name(format!("poll-mine-{ix}-{id}").into()))
            .debug_selector(move || format!("poll-mine-{ix}-{id}"))
            .flex_none()
            .text_color(t.colors.accent_text)
            .tooltip(tooltip(Text::new(Key::PollYourVote).resolve()))
            .child(icon(IconName::Check).size(px(14.)))
    });
    let fill = if a.mine || won {
        t.colors.accent
    } else {
        t.colors.border_control
    };
    let share = percent as f32 / 100.;
    div()
        .debug_selector(move || format!("poll-result-{ix}-{id}"))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s2)
                .children(words(a, place, cx))
                .children(mine)
                .when(won, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.accent_text)
                            .child(Text::new(crown).resolve()),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .ml_auto()
                        .text_size(t.text.xs)
                        .text_color(t.colors.text_muted)
                        .child(
                            Text::new(Key::PollShare)
                                .arg("percent", percent.to_string())
                                .arg("n", a.count.to_string())
                                .resolve(),
                        ),
                ),
        )
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(t.colors.bg_active)
                .child(
                    div()
                        .debug_selector(move || format!("poll-bar-{ix}-{id}"))
                        .h_full()
                        .w(relative(share))
                        .rounded_full()
                        .bg(fill),
                ),
        )
        .into_any_element()
}

/// Votes and time left, then what the viewer can do.
fn foot(
    poll: &PollRow,
    card: &Card,
    (over, now): (bool, i64),
    may_vote: bool,
    place: &Place<'_>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let votes = counted(poll.voters, Key::PollVoteOne, Key::PollVotes).resolve();
    let when = if over {
        Some(Text::new(Key::PollOver))
    } else {
        poll.time_left(now).map(countdown)
    };
    let status = match when {
        Some(when) => SharedString::from(format!("{votes} \u{b7} {}", when.resolve())),
        None => votes,
    };
    let ix = place.ix;
    let at = (place.session, place.message);
    let why = place.gates.react_off.clone();
    let vote_on = may_vote && !card.busy;
    let link = |name: &'static str, key: Key, on: bool, why: Option<SharedString>, act: Act| {
        let shell = place.shell.clone();
        let color = match (on, key == Key::PollEnd) {
            (false, _) => t.colors.interactive_muted,
            (true, true) => t.colors.text_danger,
            (true, false) => t.colors.text_link,
        };
        div()
            .id((name, ix))
            .debug_selector(move || format!("{name}-{ix}"))
            .flex_none()
            .text_size(t.text.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(Text::new(key).resolve())
            .when_some(why.filter(|_| !on), |d, why| d.tooltip(tooltip(why)))
            .when(on, |d| {
                pressable(d, cx)
                    .cursor_pointer()
                    .on_click(move |_: &ClickEvent, window, cx| {
                        drop(shell.update(cx, |s, cx| act(s, window, cx)));
                    })
            })
            .into_any_element()
    };
    let mut can: Vec<AnyElement> = Vec::new();
    if over {
        // Nothing left to do.
    } else if poll.voted() {
        can.push(link(
            "poll-remove",
            Key::PollRemoveVote,
            vote_on,
            why,
            Box::new(move |s, _, cx| {
                let action = PollAction::Vote {
                    message: at.1,
                    answers: Vec::new(),
                };
                s.poll_act(at, action, cx);
            }),
        ));
    } else if card.results {
        can.push(link(
            "poll-back",
            Key::PollBackToVoting,
            true,
            None,
            Box::new(move |s, _, cx| s.show_poll_results(at, false, cx)),
        ));
    } else {
        can.push(link(
            "poll-show",
            Key::PollShowResults,
            true,
            None,
            Box::new(move |s, _, cx| s.show_poll_results(at, true, cx)),
        ));
        let (shell, answers) = (place.shell.clone(), card.picked.clone());
        let vote = Button::new(
            ("poll-vote", ix),
            ButtonKind::Primary,
            Text::new(Key::PollVote),
        )
        .small()
        .loading(card.busy)
        .disabled(!vote_on || answers.is_empty())
        .on_click(move |_, cx| {
            let action = PollAction::Vote {
                message: at.1,
                answers: answers.clone(),
            };
            drop(shell.update(cx, |s, cx| s.poll_act(at, action, cx)));
        });
        can.push(
            div()
                .id(("poll-vote-why", ix))
                .debug_selector(move || format!("poll-vote-{ix}"))
                .flex_none()
                .when_some(why, |d, why| d.tooltip(tooltip(why)))
                .child(vote)
                .into_any_element(),
        );
    }
    // Who may delete the message may end its poll.
    if !over && !card.end_sent && place.gates.can.delete {
        can.push(link(
            "poll-end",
            Key::PollEnd,
            !card.busy && place.gates.offline.is_none(),
            place.gates.offline.clone(),
            Box::new(move |s, window, cx| s.ask_end_poll(at, window, cx)),
        ));
    }
    div()
        .mt(t.space.s3)
        .min_h(px(24.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(t.space.s3)
        .child(
            div()
                .debug_selector(move || format!("poll-status-{ix}"))
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(status),
        )
        .child(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap(t.space.s3)
                .children(can),
        )
        .into_any_element()
}

/// What a link at the foot does.
type Act = Box<dyn Fn(&mut ServerShell, &mut Window, &mut Context<ServerShell>)>;

#[cfg(test)]
mod tests {
    use owncord_ui::components::line_text;

    use super::*;

    #[test]
    fn a_long_question_is_shown_whole() {
        let question = |text: &str| line_text(text, MAX_POLL_QUESTION_CHARS);
        let longest: String = "Shall we go? ".chars().cycle().take(300).collect();
        assert_eq!(question(&longest), longest);
        let turned = question("one\n\u{202e}two");
        assert_eq!(turned, "one two");
        assert_eq!(question("တော် ညား? ញ៉ាំ?"), "တော် ညား? ញ៉ាំ?");
        assert_eq!(question(&longest.repeat(2)).chars().count(), 300);
    }

    #[test]
    fn a_vote_that_failed_says_why_and_the_words_count() {
        let refused = |c| Some(ActionOutcome::Refused(Some(c)));
        assert_eq!(outcome_error(Some(ActionOutcome::Done)), None);
        assert_eq!(
            outcome_error(refused(WsErrorCode::PollEnded)),
            Some(Key::PollHasEnded)
        );
        assert_eq!(
            outcome_error(refused(WsErrorCode::Internal)),
            Some(Key::PollFailed)
        );
        assert_eq!(outcome_error(None), Some(Key::ErrorNotConnected));
        assert_eq!(countdown(TimeLeft::Hours(1)).resolve(), "Ends in 1 hour");
        assert_eq!(countdown(TimeLeft::Days(3)).resolve(), "Ends in 3 days");
    }

    #[test]
    fn untouched_polls_make_room_and_one_on_its_way_stays() {
        let mut cards = PollCards::default();
        let at = |n: usize| {
            let id = i64::try_from(n + 1).unwrap();
            (SessionId::new(1).unwrap(), MessageId::new(id).unwrap())
        };
        cards.change(at(0), |c| c.busy = true);
        for n in 1..=ROOM {
            cards.change(at(n), |c| c.picked = vec![1]);
        }
        assert!(cards.0.len() <= ROOM);
        assert!(cards.get(at(0)).busy);
        assert_eq!(cards.get(at(ROOM)).picked, [1]);
    }
}
