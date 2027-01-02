//! The open report, top to bottom: what it says, the notes and closing it.

use std::rc::Rc;

use gpui::InteractiveElement as _;
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::moderation::{MAX_NOTE_CHARS, Outcome, QueueState, ReportDetail, ReportStep};
use owncord_ui::moderation_words::plain_line;
use owncord_ui::moderation_words::{outcome_key, report_title, state_key};
use owncord_ui::{ButtonKind, Key, Text, Theme};

use super::acts::row;
use crate::center::queue::Load;
use crate::center::reports::{Holder, ReportWrite, holder};
use crate::center::{Missing, ModerationCenter};
use crate::parts::{button, choices, facts, heading, hint_key, title, unsent, written, wrong};

/// How a report can be closed, in the order they are drawn.
const OUTCOMES: [(Outcome, Key); 3] = [
    (Outcome::Actioned, Key::ModOutcomeActioned),
    (Outcome::NoAction, Key::ModOutcomeNoAction),
    (Outcome::Duplicate, Key::ModOutcomeDuplicate),
];

pub(super) type Cx<'a> = Context<'a, ModerationCenter>;

impl ModerationCenter {
    /// The open report, top to bottom.
    pub(crate) fn report(&self, window: &Window, cx: &mut Cx) -> Vec<AnyElement> {
        let queue = self.reports.clone();
        let q = queue.read(cx);
        let (Some(Load::Ready(r)), Some(me)) = (q.detail(), self.me) else {
            return Vec::new();
        };
        let (r, busy) = (r.clone(), q.writing());
        let mine = holder(&r, me);
        let mut out = vec![
            title(report_title(r.target_type, r.reason), cx),
            self.report_facts(&r, cx),
        ];
        if !r.detail.is_empty() {
            out.push(heading(Key::ModReporterDetails, cx));
            out.push(written(&r.detail, cx));
        }
        out.push(heading(Key::ModEvidence, cx));
        out.push(self.evidence(&r, busy, cx));
        out.push(heading(Key::ModNotes, cx));
        out.extend(self.notes(&r, mine, cx));
        out.push(heading(Key::ModHistory, cx));
        out.push(self.history(&r, cx));
        out.push(heading(Key::ModReview, cx));
        out.extend(self.review(mine, busy, window, cx));
        out.extend(self.actions_form(&r, mine, busy, cx));
        out
    }

    /// Taking the report, adding a note to it and closing it.
    fn review(&self, mine: Holder, busy: bool, window: &Window, cx: &mut Cx) -> Vec<AnyElement> {
        let mut out = Vec::new();
        match mine {
            Holder::Nobody => {
                out.push(hint_key(Key::ModTakeHint, cx));
                let take = Self::on_use(cx, |this, _, cx| this.send_report(ReportWrite::Take, cx));
                let kind = ButtonKind::Primary;
                let take = button("mod-take", kind, Key::ModTake, None, busy, take);
                out.push(row(cx).child(take).into_any_element());
            }
            Holder::Other => out.push(hint_key(Key::ModTakenHint, cx)),
            Holder::OwnReport => out.push(hint_key(Key::ModOwnReport, cx)),
            Holder::Closed => out.push(hint_key(Key::ModCloseHint, cx)),
            Holder::Me => {}
        }
        if mine == Holder::Me {
            out.push(hint_key(Key::ModReportMine, cx));
            out.push(self.note_field(busy, cx));
            out.push(heading(Key::ModClose, cx));
            out.push(self.close_form(busy, window, cx));
        } else if !self.note.value(cx).trim().is_empty() {
            out.push(unsent("mod-note", &self.note, Key::ModUnsentNote, cx));
        }
        out
    }

    fn report_facts(&self, r: &ReportDetail, cx: &App) -> AnyElement {
        let names = self.names();
        let rows = self.reports.read(cx).rows().ready();
        let row = rows.and_then(|rows| rows.iter().find(|row| row.id == r.id));
        let status = match r.state {
            QueueState::Resolved | QueueState::Dismissed | QueueState::SubjectErased => {
                outcome_key(r.outcome)
            }
            state => state_key(state),
        };
        let mut all = vec![
            (
                Key::ModFactAbout,
                names.both(r.subject_id, row.map(|r| r.subject_name.as_str()), cx),
            ),
            (
                Key::ModFactReporter,
                names.both(r.reporter_id, row.map(|r| r.reporter_name.as_str()), cx),
            ),
            (Key::ModFactStatus, Text::new(status).resolve()),
            (
                Key::ModFactAssignee,
                match r.assignee_id {
                    None => Text::new(Key::ModFactNobody).resolve(),
                    who => names.short(who, cx),
                },
            ),
            (Key::ModFactSent, names.time(&r.created_at.0, cx)),
        ];
        if let Some(at) = &r.closed_at {
            all.push((Key::ModFactClosed, names.time(&at.0, cx)));
        }
        facts(all, cx)
    }

    pub(crate) fn send_report(&mut self, write: ReportWrite, cx: &mut Cx) {
        self.send(&self.reports, write, cx);
    }

    fn notes(&self, r: &ReportDetail, mine: Holder, cx: &App) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        // The server never sends a reporter the notes on their own report.
        if mine == Holder::OwnReport || (self.me.is_some() && r.reporter_id == self.me) {
            return vec![hint_key(Key::ModNotesHidden, cx)];
        }
        if r.notes.is_empty() {
            let noted = r.events.iter().any(|e| e.action == ReportStep::Noted);
            let key = if noted && r.closed_at.is_some() {
                Key::ModNotesGone
            } else {
                Key::ModNotesNone
            };
            return vec![hint_key(key, cx)];
        }
        let names = self.names();
        (r.notes.iter())
            .map(|n| {
                let by = Text::new(Key::ModNoteBy)
                    .arg("name", names.short(n.author_id, cx))
                    .arg("time", names.time(&n.created_at.0, cx));
                div()
                    .mb(t.space.s2)
                    .child(written(&n.body, cx))
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(t.colors.text_muted)
                            .child(by.resolve()),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn note_field(&self, busy: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let add = Self::on_use(cx, |this, _, cx| this.add_note(cx));
        let missing = match self.missing {
            Some(Missing::Note(Key::ModNoteTooLong)) => {
                Some(Text::new(Key::ModNoteTooLong).arg("max", MAX_NOTE_CHARS.to_string()))
            }
            Some(Missing::Note(key)) => Some(Text::new(key)),
            _ => None,
        };
        div()
            .mt(t.space.s2)
            .child(
                div()
                    .debug_selector(|| "mod-note".into())
                    .child(self.note.render_area("mod-note-field".into())),
            )
            .children(missing.map(|text| wrong("mod-note-error", text, cx)))
            .child(row(cx).mt(t.space.s2).child(button(
                "mod-note-add",
                ButtonKind::Secondary,
                Key::ModNoteAdd,
                None,
                busy,
                add,
            )))
            .into_any_element()
    }

    fn add_note(&mut self, cx: &mut Cx) {
        let text = plain_line(&self.note.value(cx));
        self.missing = if text.is_empty() {
            Some(Missing::Note(Key::ModNoteEmpty))
        } else if text.chars().count() > MAX_NOTE_CHARS {
            Some(Missing::Note(Key::ModNoteTooLong))
        } else {
            self.send_report(ReportWrite::Note(text), cx);
            None
        };
        cx.notify();
    }

    fn close_form(&self, busy: bool, window: &Window, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let me = cx.weak_entity();
        let pick: crate::parts::OnPick = Rc::new(move |i, _, cx| {
            me.update(cx, |this, cx| {
                this.outcome = OUTCOMES.get(i).map(|(outcome, _)| *outcome);
                this.missing = None;
                cx.notify();
            })
            .ok();
        });
        let chosen = OUTCOMES.iter().position(|(o, _)| Some(*o) == self.outcome);
        let close = Self::on_use(cx, |this, _, cx| match this.outcome {
            Some(outcome) => this.send_report(ReportWrite::Close(outcome), cx),
            None => {
                this.missing = Some(Missing::Outcome);
                cx.notify();
            }
        });
        let missing = self.missing == Some(Missing::Outcome);
        div()
            .child(choices(
                "mod-outcome",
                &OUTCOMES.map(|(_, label)| label),
                &self.outcome_focus,
                chosen,
                &pick,
                window,
                cx,
            ))
            .when(missing, |d| {
                d.child(wrong("mod-close-error", Text::new(Key::ModClosePick), cx))
            })
            .child(
                row(cx)
                    .mt(t.space.s2)
                    .child(button(
                        "mod-close-report",
                        ButtonKind::Primary,
                        Key::ModCloseButton,
                        None,
                        busy,
                        close,
                    ))
                    .child(hint_key(Key::ModCloseHint, cx)),
            )
            .into_any_element()
    }
}
