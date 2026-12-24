//! "Create a poll" (UI-100), from the "+" of a message box: a question, two
//! to ten answers with an emoji each, how long it runs, and whether a voter
//! may pick several. A failed post keeps everything. Sending the same poll
//! again uses the same id, so the server never posts it twice.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/PollComposer.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, ElementId, Entity,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, Point, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    ActionOutcome, ClientMessageId, MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS,
    MAX_POLL_QUESTION_CHARS, MIN_POLL_ANSWERS, POLL_HOURS, PollAction, PollDraft, PollProblem,
    WsErrorCode,
};
use owncord_ui::components::{emoji_or_text, label_text};
use owncord_ui::dialog::{buttons, close_later, error_line, frame, present};
use owncord_ui::errors::refusal;
use owncord_ui::kit::{IconName, MenuItem, icon, tooltip};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{
    Button, ButtonKind, CheckBox, FieldEvent, Key, OverlayHost, Text, TextField, Theme, pressable,
};
use owncord_viewmodel::DraftKey;

use super::messages::{EMOJI_DECODE, Names};
use super::shell::ServerShell;
use crate::ChatActions;

/// How long a poll runs unless another time is chosen.
const DEFAULT_HOURS: u32 = 24;
/// The answers scroll past this height, so the buttons stay on screen.
const ANSWERS_HEIGHT: f32 = 300.;

/// An answer being written.
struct Answer {
    /// Its place in the order they were added, for element ids.
    id: u64,
    field: TextField,
    /// Empty for none.
    emoji: String,
    /// Its row, which scrolls into view when the keyboard comes to it.
    row: FocusHandle,
    _events: [Subscription; 2],
}

/// "Create a poll" over the shell.
pub(crate) struct CreatePollDialog {
    shell: WeakEntity<ServerShell>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    names: Names,
    window: AnyWindowHandle,
    /// The conversation it was opened from.
    at: DraftKey,
    question: TextField,
    answers: Vec<Answer>,
    scroll: ScrollHandle,
    next_id: u64,
    hours: u32,
    multi: bool,
    busy: bool,
    error: Option<Key>,
    /// The poll sent last and its id: the same poll keeps it.
    sent: Option<(PollDraft, ClientMessageId)>,
    /// Sending again can help: no answer came.
    again: bool,
    _events: Subscription,
}

/// The dialog's line for how a post ended, and whether sending the same
/// poll again can help; `None` when it was posted.
fn outcome_error(outcome: Option<ActionOutcome>) -> Option<(Key, bool)> {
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

/// "4 hours", "3 days", "1 week".
fn duration(hours: u32) -> Text {
    let n = |key, n: u32| Text::new(key).arg("n", n.to_string());
    match hours {
        1 => Text::new(Key::PollHourOne),
        168 => Text::new(Key::PollWeek),
        h if h > 24 && h % 24 == 0 => n(Key::PollDays, h / 24),
        h => n(Key::PollHours, h),
    }
}

/// "Answer 1" in the first empty field.
fn answer_hint(at: usize) -> Text {
    Text::new(Key::PollAnswerHint).arg("n", (at + 1).to_string())
}

/// What is wrong that the empty fields do not show by themselves.
fn problem_text(problem: PollProblem) -> Option<Key> {
    match problem {
        PollProblem::NoQuestion | PollProblem::FewAnswers => None,
        PollProblem::LongQuestion => Some(Key::PollLongQuestion),
        PollProblem::LongAnswer => Some(Key::PollLongAnswer),
        PollProblem::Control => Some(Key::PollControl),
    }
}

impl CreatePollDialog {
    /// Opens the dialog over `shell` for the conversation `at`.
    pub(crate) fn open(
        shell: &ServerShell,
        weak: WeakEntity<ServerShell>,
        at: DraftKey,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let host = shell.overlay.clone();
        let (chat, names) = (Rc::clone(&shell.chat), Rc::clone(&shell.names));
        let question = TextField::new(Text::new(Key::PollQuestionHint), false, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let events =
                question.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                    FieldEvent::Submit => this.focus_answer(0, window, cx),
                    FieldEvent::Changed => this.changed(cx),
                });
            let mut dialog = Self {
                shell: weak,
                chat,
                host: host.downgrade(),
                names,
                window: handle,
                at,
                question,
                answers: Vec::new(),
                scroll: ScrollHandle::new(),
                next_id: 0,
                hours: DEFAULT_HOURS,
                multi: false,
                busy: false,
                error: None,
                sent: None,
                again: false,
                _events: events,
            };
            for _ in 0..MIN_POLL_ANSWERS {
                dialog.add_answer(window, cx);
            }
            dialog
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.question.focus(window, cx));
        dialog
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.again = false;
        let written = |s: &str| !s.trim().is_empty();
        let draft = self.draft(cx);
        if written(&draft.question) || draft.answers.iter().any(|a| written(&a.0)) {
            drop(self.host.update(cx, |o, _| o.keep_on_scrim()));
        }
        cx.notify();
    }

    fn add_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.answers.len() >= MAX_POLL_ANSWERS {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let field = TextField::new(answer_hint(self.answers.len()), false, window, cx);
        let events = field.subscribe(
            window,
            cx,
            move |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Submit => this.after_answer(id, window, cx),
                FieldEvent::Changed => this.changed(cx),
            },
        );
        let row = cx.focus_handle();
        let entered = cx.on_focus_in(&row, window, move |this: &mut Self, _, cx| {
            if let Some(n) = this.answers.iter().position(|a| a.id == id) {
                this.scroll.scroll_to_item(n);
                // The focus moves in a draw, where a redraw cannot be asked.
                let me = cx.entity().downgrade();
                cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
            }
        });
        self.answers.push(Answer {
            id,
            field,
            emoji: String::new(),
            row,
            _events: [events, entered],
        });
        self.number(window, cx);
        cx.notify();
    }

    /// Numbers the empty fields again.
    fn number(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (n, a) in self.answers.iter().enumerate() {
            a.field.set_placeholder(answer_hint(n), window, cx);
        }
    }

    fn remove_answer(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.answers.iter().position(|a| a.id == id) else {
            return;
        };
        if self.busy || self.answers.len() <= MIN_POLL_ANSWERS {
            return;
        }
        self.answers.remove(n);
        self.number(window, cx);
        self.focus_answer(n.min(self.answers.len() - 1), window, cx);
        self.changed(cx);
    }

    fn focus_answer(&self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.answers.get(n) {
            a.field.focus(window, cx);
        }
    }

    /// Enter in an answer: on to the next, which is added after the last.
    fn after_answer(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.answers.iter().position(|a| a.id == id) else {
            return;
        };
        let empty = self.answers[n].field.value(cx).trim().is_empty();
        if n + 1 == self.answers.len() && !empty && !self.busy {
            self.add_answer(window, cx);
        }
        self.focus_answer(n + 1, window, cx);
    }

    /// Opens the emoji picker for an answer, at its button.
    fn choose_emoji(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let me = cx.entity().downgrade();
        let pick = Rc::new(move |emoji: String, _: &mut Window, cx: &mut App| {
            drop(me.update(cx, |d, cx| d.set_emoji(id, emoji, cx)));
        });
        let session = self.at.session;
        drop(
            self.shell
                .update(cx, |s, cx| s.open_picker_at(at, pick, session, window, cx)),
        );
    }

    fn set_emoji(&mut self, id: u64, emoji: String, cx: &mut Context<Self>) {
        if let Some(a) = self.answers.iter_mut().find(|a| a.id == id) {
            a.emoji = emoji;
            self.changed(cx);
        }
    }

    fn draft(&self, cx: &App) -> PollDraft {
        PollDraft {
            question: self.question.value(cx).to_string(),
            answers: self
                .answers
                .iter()
                .map(|a| (a.field.value(cx).to_string(), a.emoji.clone()))
                .collect(),
            hours: self.hours,
            multi: self.multi,
        }
    }

    /// Post, or Retry.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        if self.busy || draft.problem().is_some() {
            return;
        }
        self.set_busy(true, cx);
        self.error = None;
        let (chat, at) = (Rc::clone(&self.chat), self.at);
        let known = (self.sent.as_ref())
            .filter(|(sent, _)| *sent == draft)
            .map(|(_, id)| *id);
        cx.spawn(async move |me, cx| {
            let id = match known {
                Some(id) => Some(id),
                None => cx.update(|cx| chat.new_message_id(at.session, cx)).await,
            };
            let outcome = match id {
                None => None,
                Some(id) => {
                    let kept = me.update(cx, |d, _| d.sent = Some((draft.clone(), id)));
                    if kept.is_err() {
                        return;
                    }
                    let action = PollAction::Create {
                        channel: at.channel,
                        id,
                        draft,
                    };
                    cx.update(|cx| chat.poll_action(at.session, action, cx))
                        .await
                }
            };
            drop(me.update(cx, |d, cx| d.answered(outcome, cx)));
        })
        .detach();
        cx.notify();
    }

    fn answered(&mut self, outcome: Option<ActionOutcome>, cx: &mut Context<Self>) {
        self.set_busy(false, cx);
        match outcome_error(outcome) {
            None => close_later(&self.host, cx.entity_id(), self.window, cx),
            Some((key, again)) => {
                self.error = Some(key);
                self.again = again;
            }
        }
        cx.notify();
    }

    /// The dialog stays open while the poll is on its way.
    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        drop(self.host.update(cx, |o, _| o.hold(busy)));
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            close_later(&self.host, cx.entity_id(), self.window, cx);
        }
    }

    fn answer_row(
        &self,
        n: usize,
        a: &Answer,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let id = a.id;
        let hover = t.colors.bg_hover;
        let small = |name: &str| {
            let name = format!("poll-{name}-{n}");
            let selector = name.clone();
            div()
                .id(ElementId::Name(name.into()))
                .debug_selector(move || selector.clone())
                .flex_none()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(t.radius.sm)
                .text_color(t.colors.text_muted)
        };
        let set = !a.emoji.is_empty();
        let face: AnyElement = if set {
            let names = Rc::clone(&self.names.borrow());
            let picture = names.picture_of(&a.emoji, EMOJI_DECODE, window.scale_factor(), cx);
            emoji_or_text(picture, label_text(&a.emoji), px(20.))
        } else {
            icon(IconName::FaceSlightlySmiling)
                .size(px(18.))
                .into_any_element()
        };
        let tip = if set {
            Key::PollAnswerNoEmoji
        } else {
            Key::PollAnswerEmoji
        };
        let can_go = !self.busy && self.answers.len() > MIN_POLL_ANSWERS;
        let used = a.field.value(cx).trim().chars().count();
        let input = SharedString::from(format!("poll-answer-{n}"));
        let selector = input.clone();
        div()
            .track_focus(&a.row)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .flex()
            .items_center()
            .gap(t.space.s1)
            .child(
                pressable(small("emoji"), cx)
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .tooltip(tooltip(Text::new(tip).resolve()))
                    .child(face)
                    .on_click(cx.listener(move |d, ev: &ClickEvent, window, cx| {
                        if set && !d.busy {
                            d.set_emoji(id, String::new(), cx);
                        } else {
                            d.choose_emoji(id, ev.position(), window, cx);
                        }
                    })),
            )
            .child(
                div()
                    .debug_selector(move || selector.to_string())
                    .flex_1()
                    .min_w_0()
                    .child(
                        a.field
                            .render_counted(input.into(), used, MAX_POLL_ANSWER_CHARS, cx),
                    ),
            )
            .child(
                small("remove")
                    .child(icon(IconName::X).size(px(16.)))
                    .when(!can_go, |d| d.opacity(0.4))
                    .when(can_go, |d| {
                        pressable(d, cx)
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .tooltip(tooltip(Text::new(Key::PollAnswerRemove).resolve()))
                            .on_click(cx.listener(move |d, _, window, cx| {
                                d.remove_answer(id, window, cx);
                            }))
                    }),
            )
    }

    /// How long it runs, and whether a voter may pick several.
    fn options(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (me, multi) = (cx.entity().downgrade(), cx.entity().downgrade());
        let now = self.hours;
        let hours = Button::new("poll-hours", ButtonKind::Secondary, duration(now))
            .caret()
            .disabled(self.busy)
            .with_menu_from(move |_| {
                let item = |hours: u32| {
                    let me = me.clone();
                    MenuItem::new(duration(hours), move |_, cx| {
                        drop(me.update(cx, |d, cx| {
                            d.hours = hours;
                            d.changed(cx);
                        }));
                    })
                    .picked(hours == now)
                };
                POLL_HOURS.into_iter().map(item).collect()
            });
        div()
            .mt(t.space.s4)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .child(Text::new(Key::PollDuration).resolve())
                    .child(div().debug_selector(|| "poll-hours".into()).child(hours)),
            )
            .child(
                div().debug_selector(|| "poll-multi".into()).child(
                    CheckBox::new("poll-multi", Text::new(Key::PollMulti))
                        .checked(self.multi)
                        .on_change(move |on, _, cx| {
                            drop(multi.update(cx, |d, cx| {
                                if !d.busy {
                                    d.multi = on;
                                    d.changed(cx);
                                }
                            }));
                        }),
                ),
            )
    }
}

impl Render for CreatePollDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, post) = (cx.entity().downgrade(), cx.entity().downgrade());
        let problem = self.draft(cx).problem();
        let error = self.error.or_else(|| problem.and_then(problem_text));
        let heading = |key: Key| {
            div()
                .mt(t.space.s4)
                .mb(t.space.s2)
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve().to_uppercase())
        };
        let rows: Vec<_> = (self.answers.iter().enumerate())
            .map(|(n, a)| self.answer_row(n, a, window, cx))
            .collect();
        let full = self.answers.len() >= MAX_POLL_ANSWERS;
        let used = self.question.value(cx).trim().chars().count();
        frame(&t, Text::new(Key::PollCreateTitle))
            .w(px(480.))
            .debug_selector(|| "create-poll".into())
            .child(heading(Key::PollQuestion).mt_0())
            .child(div().debug_selector(|| "poll-question".into()).child(
                self.question.render_counted(
                    "poll-question".into(),
                    used,
                    MAX_POLL_QUESTION_CHARS,
                    cx,
                ),
            ))
            .child(heading(Key::PollAnswers))
            .child(
                div()
                    .id("poll-answers")
                    // Room for the focus ring, which the scroll area clips.
                    .m(px(-3.))
                    .p(px(3.))
                    .max_h(px(ANSWERS_HEIGHT))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(t.space.s2)
                    .children(rows)
                    .with_bar_of(&self.scroll, Bar::List),
            )
            .child(
                div().mt(t.space.s2).flex().child(
                    div().debug_selector(|| "poll-add".into()).child(
                        Button::new(
                            "poll-add",
                            ButtonKind::Secondary,
                            Text::new(Key::PollAnswerAdd),
                        )
                        .leading_icon(IconName::Plus)
                        .small()
                        .disabled(full || self.busy)
                        .on_click({
                            let me = cx.entity().downgrade();
                            move |window, cx| {
                                drop(me.update(cx, |d, cx| {
                                    d.add_answer(window, cx);
                                    d.focus_answer(d.answers.len() - 1, window, cx);
                                }));
                            }
                        }),
                    ),
                ),
            )
            .child(self.options(cx))
            .when_some(error, |d, key| {
                d.child(error_line(&t, "create-poll-error", Text::new(key)))
            })
            .child(buttons(
                &t,
                "create-poll",
                Text::new(if self.again {
                    Key::PollRetry
                } else {
                    Key::PollPost
                }),
                problem.is_none(),
                self.busy,
                move |_, cx| drop(cancel.update(cx, |d, cx| d.cancel(cx))),
                move |_, cx| drop(post.update(cx, |d, cx| d.submit(cx))),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
