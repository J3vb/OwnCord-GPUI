//! The open report: what it says, what may be done, the notes, closing it
//! and its history.

use std::rc::Rc;

use gpui::InteractiveElement as _;
use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, ParentElement as _, SharedString,
    Styled as _, Task, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{
    ActionKind, ActionRow, EvidenceFile, EvidenceRow, EvidenceWithheld, MAX_NOTE_CHARS, Outcome,
    QueueState, ReportDetail, ReportEvent, ReportStep,
};
use owncord_client::types::{ChannelId, UserId};
use owncord_services::{Spot, member_picture};
use owncord_ui::components::{body_text, label_text};
use owncord_ui::kit::IconName;
use owncord_ui::{Avatar, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{files, now_unix, parse_server_time};

use crate::act_dialog::ActDialog;
use crate::center::{Missing, ModerationCenter};
use crate::parts::{button, choices, facts, heading, hint, hint_key, title, written, wrong};
use crate::queue::Load;
use crate::reports::{Holder, Offers, ReportWrite, holder, offers};
use crate::words::{file_name, report_refused};
use owncord_ui::moderation_words::plain_line;
use owncord_ui::moderation_words::{kind_key, outcome_key, reason_key, report_title, state_key};

/// How a report can be closed, in the order they are drawn.
const OUTCOMES: [(Outcome, Key); 3] = [
    (Outcome::Actioned, Key::ModOutcomeActioned),
    (Outcome::NoAction, Key::ModOutcomeNoAction),
    (Outcome::Duplicate, Key::ModOutcomeDuplicate),
];

type Cx<'a> = Context<'a, ModerationCenter>;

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
        out.extend(self.act_buttons(&r, mine, busy, cx));
        out.push(heading(Key::ModNotes, cx));
        out.extend(self.notes(&r, mine, cx));
        if mine == Holder::Me {
            out.push(self.note_field(busy, cx));
            out.push(heading(Key::ModClose, cx));
            out.push(self.close_form(busy, window, cx));
        }
        out.push(heading(Key::ModHistory, cx));
        out.push(self.history(&r, cx));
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

    /// Whether the user has not agreed to see `channel`, or took it back.
    fn blocked(&self, channel: Option<ChannelId>, cx: &App) -> bool {
        channel
            .and_then(|id| self.models.read(cx).channel(self.session, id))
            .is_some_and(|c| c.nsfw && !c.nsfw_acknowledged)
    }

    fn evidence(&self, r: &ReportDetail, busy: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let stack = div()
            .debug_selector(|| "mod-evidence".into())
            .flex()
            .flex_col()
            .items_start()
            .gap(t.space.s2);
        let withheld = r.evidence_withheld.or_else(|| {
            (!r.evidence.is_empty() && self.blocked(r.channel_id, cx))
                .then_some(EvidenceWithheld::Consent)
        });
        match (withheld, r.channel_id) {
            (Some(EvidenceWithheld::Consent), Some(channel)) => {
                let agree = Self::on_use(cx, move |this, _, cx| {
                    this.send_report(ReportWrite::Agree(channel), cx);
                });
                return stack
                    .child(hint_key(Key::ModEvidenceConsent, cx))
                    .child(button(
                        "mod-evidence-agree",
                        ButtonKind::Secondary,
                        Key::ModEvidenceAgree,
                        None,
                        busy,
                        agree,
                    ))
                    .into_any_element();
            }
            (Some(_), _) => {
                return stack
                    .child(hint_key(Key::ModEvidenceUnavailable, cx))
                    .into_any_element();
            }
            (None, _) if r.evidence.is_empty() && r.evidence.skipped() == 0 => {
                return stack
                    .child(hint_key(Key::ModEvidenceNone, cx))
                    .into_any_element();
            }
            (None, _) => {}
        }
        let rows: Vec<_> = r
            .evidence
            .iter()
            .map(|e| self.evidence_row(e, cx))
            .collect();
        stack
            .child(div().w_full().flex().flex_col().children(rows))
            .when(r.evidence.skipped() > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "mod-evidence-unread".into())
                        .child(hint_key(Key::ModEvidenceUnread, cx)),
                )
            })
            .child(hint_key(Key::ModEvidenceHint, cx))
            .into_any_element()
    }

    fn evidence_row(&self, e: &EvidenceRow, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let reported = e.seq == 0;
        let names = self.names();
        let name = names.short(e.author_id, cx);
        let picture = e.author_id.and_then(|user| {
            let spot = Spot("mod-evidence", e.seq);
            member_picture(names.models.read(cx), names.session, user, spot, cx)
        });
        let files: Vec<_> = (e.attachments.iter())
            .map(|f| hint(file_line(f), cx))
            .collect();
        let seq = e.seq;
        div()
            .debug_selector(move || format!("mod-evidence-{seq}"))
            .flex()
            .gap(t.space.s2)
            .px(t.space.s2)
            .py(t.space.s1)
            .border_l_2()
            .border_color(if reported { c.accent } else { c.border })
            .when(reported, |d| d.bg(c.bg_active))
            .child(Avatar::new(name.clone(), px(24.)).picture(picture))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s2)
                            .text_size(t.text.sm)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.text_normal)
                                    .child(name),
                            )
                            .when(reported, |d| {
                                d.child(
                                    div()
                                        .text_size(t.text.xs)
                                        .text_color(c.text_muted)
                                        .child(Text::new(Key::ModEvidenceReported).resolve()),
                                )
                            }),
                    )
                    .child(if e.content.is_empty() {
                        hint_key(Key::ModEvidenceNoText, cx)
                    } else {
                        written(&e.content, cx)
                    })
                    .children(files),
            )
            .into_any_element()
    }

    /// The actions, or why there are none.
    fn act_buttons(
        &self,
        r: &ReportDetail,
        mine: Holder,
        busy: bool,
        cx: &mut Cx,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let Some(me) = self.me else { return Vec::new() };
        let may = self.offered(r, me, cx);
        let mut out = Vec::new();
        let lift = may.lift.zip(r.subject_id);
        if mine != Holder::Closed || lift.is_some() {
            out.push(heading(Key::ModActions, cx));
        }
        match mine {
            Holder::Nobody => {
                out.push(hint_key(Key::ModTakeHint, cx));
                let take = Self::on_use(cx, |this, _, cx| this.send_report(ReportWrite::Take, cx));
                out.push(
                    row(cx)
                        .mt(t.space.s2)
                        .child(button(
                            "mod-take",
                            ButtonKind::Primary,
                            Key::ModTake,
                            None,
                            busy,
                            take,
                        ))
                        .into_any_element(),
                );
            }
            Holder::Other => out.push(hint_key(Key::ModTakenHint, cx)),
            Holder::OwnReport => out.push(hint_key(Key::ModOwnReport, cx)),
            Holder::Me | Holder::Closed => {}
        }
        if !may.acts.is_empty() {
            let buttons: Vec<_> = (may.acts.iter())
                .filter_map(|kind| act_button(*kind, busy, cx))
                .collect();
            out.push(row(cx).mb(t.space.s2).children(buttons).into_any_element());
        }
        if mine == Holder::Me && r.subject_id.is_some() {
            let as_high = self.stands_as_high(r, cx);
            let hint = [Key::ModActionsHint, Key::ModAsHigh][usize::from(as_high)];
            out.push(hint_key(hint, cx));
        }
        if may.removed {
            out.push(hint_key(Key::ModRemoved, cx));
        }
        if let Some((end, subject)) = lift {
            let until = Text::new(Key::ModTimeoutRuns).arg("time", self.names().time(&end, cx));
            out.push(hint(until.resolve(), cx));
            let lift = Self::on_use(cx, move |this, _, cx| {
                this.send_report(ReportWrite::LiftTimeout(subject), cx);
            });
            out.push(
                row(cx)
                    .mt(t.space.s2)
                    .child(button(
                        "mod-lift",
                        ButtonKind::Secondary,
                        Key::ModLiftTimeout,
                        None,
                        busy,
                        lift,
                    ))
                    .into_any_element(),
            );
        }
        out
    }

    /// Opens the window for `kind` on the member of the open report.
    fn ask_act(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Cx) {
        let q = self.reports.read(cx);
        let Some(Load::Ready(r)) = q.detail() else {
            return;
        };
        let row = (q.rows().ready()).and_then(|rows| rows.iter().find(|row| row.id == r.id));
        let listed = row.map(|r| r.subject_name.as_str());
        let name = self.names().both(r.subject_id, listed, cx);
        let (me, id) = (cx.weak_entity(), r.id.clone());
        let send = Rc::new(move |act, reason, _: &mut Window, cx: &mut App| {
            let write = ReportWrite::Act(act, reason);
            let answer = me.update(cx, |this, cx| {
                let may = this.may_still(&id, kind, cx);
                may.then(|| this.reports.update(cx, |q, cx| q.write(write.clone(), cx)))?
            });
            let Ok(Some(answer)) = answer else {
                return Task::ready(Err(Text::new(Key::ModNotSent)));
            };
            cx.background_executor().spawn(async move {
                let answer = answer.await;
                answer
                    .map(drop)
                    .map_err(|e| Text::new(report_refused(&write, e)))
            })
        });
        ActDialog::open(&self.overlay.clone(), kind, name, send, window, cx);
    }

    /// Whether `kind` is still offered on the report `id`: while the window
    /// was open the report or the user's rights may have changed.
    fn may_still(&self, id: &str, kind: ActionKind, cx: &mut Cx) -> bool {
        let (Some(Load::Ready(r)), Some(me)) = (self.reports.read(cx).detail(), self.me) else {
            return false;
        };
        r.id == id && self.offered(r, me, cx).acts.contains(&kind)
    }

    fn offered(&self, r: &ReportDetail, me: UserId, cx: &App) -> Offers {
        let rights = self.actions.rights(self.session, cx);
        offers(r, me, rights, self.stands_as_high(r, cx), now_unix())
    }

    fn stands_as_high(&self, r: &ReportDetail, cx: &App) -> bool {
        let models = self.models.read(cx);
        (r.subject_id).is_some_and(|who| models.stands_as_high(self.session, who, cx))
    }

    pub(crate) fn send_report(&mut self, write: ReportWrite, cx: &mut Cx) {
        self.reports.update(cx, |q, cx| q.write(write, cx));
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
            Some(Missing::Note(Key::ModTooLong)) => {
                Some(Text::new(Key::ModTooLong).arg("max", MAX_NOTE_CHARS.to_string()))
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
            Some(Missing::Note(Key::ModTooLong))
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

    fn history(&self, r: &ReportDetail, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let mut all: Vec<(Option<i64>, AnyElement)> = (r.events.iter())
            .map(|e| (parse_server_time(&e.created_at.0), self.step(r, e, cx)))
            .chain(
                (r.actions.iter())
                    .map(|a| (parse_server_time(&a.created_at.0), self.action(a, cx))),
            )
            .collect();
        // Both lists are in order already; a time that cannot be read keeps
        // its place at the start.
        all.sort_by_key(|(at, _)| *at);
        div()
            .debug_selector(|| "mod-history".into())
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .children(all.into_iter().map(|(_, line)| line))
            .into_any_element()
    }

    fn step(&self, r: &ReportDetail, e: &ReportEvent, cx: &App) -> AnyElement {
        let names = self.names();
        let by = |key| Text::new(key).arg("name", names.short(e.actor_id, cx));
        let what = match e.action {
            ReportStep::Created => Text::new(Key::ModHistorySent)
                .arg("reason", Text::new(reason_key(r.reason)).resolve()),
            ReportStep::Assigned => by(Key::ModHistoryTaken),
            ReportStep::Noted => by(Key::ModHistoryNoted),
            ReportStep::Closed => by(Key::ModHistoryClosed)
                .arg("outcome", Text::new(outcome_key(r.outcome)).resolve()),
            ReportStep::Unknown => by(Key::ModHistoryOther),
        };
        self.history_line(&what, &e.created_at.0, cx)
    }

    fn action(&self, a: &ActionRow, cx: &App) -> AnyElement {
        let names = self.names();
        let what = Text::new(Key::ModHistoryAction)
            .arg("name", names.short(a.actor_id, cx))
            .arg("action", Text::new(kind_key(a.kind)).resolve());
        let reason = (!a.reason.is_empty())
            .then(|| Text::new(Key::ModHistoryReason).arg("reason", body_text(&a.reason)));
        let end = match (&a.lifted_at, &a.expires_at) {
            (Some(at), _) => Some((Key::ModHistoryLifted, at)),
            (None, Some(at)) => Some((Key::ModHistoryUntil, at)),
            (None, None) => None,
        }
        .map(|(key, at)| Text::new(key).arg("time", names.time(&at.0, cx)));
        div()
            .child(self.history_line(&what, &a.created_at.0, cx))
            .children(
                (reason.into_iter().chain(end))
                    .map(|line| div().pl(px(12.)).child(hint(line.resolve(), cx))),
            )
            .into_any_element()
    }

    fn history_line(&self, what: &Text, at: &str, cx: &App) -> AnyElement {
        let line = Text::new(Key::ModHistoryLine)
            .arg("what", what.resolve())
            .arg("time", self.names().time(at, cx));
        hint(line.resolve(), cx)
    }
}

/// What the line about a file of the evidence says: its name, type and size.
fn file_line(f: &EvidenceFile) -> SharedString {
    let kind = if f.mime.is_empty() { "?" } else { &f.mime };
    Text::new(Key::ModEvidenceFile)
        .arg("name", file_name(&f.filename))
        .arg("type", label_text(kind))
        .arg("size", files::size_text(f.size))
        .resolve()
}

fn row(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div().flex().flex_wrap().items_center().gap(t.space.s2)
}

/// The button that opens the window for `kind`.
fn act_button(kind: ActionKind, busy: bool, cx: &mut Cx) -> Option<AnyElement> {
    let (id, label, face, style) = match kind {
        ActionKind::Warning => (
            "mod-act-warn",
            Key::ModWarn,
            IconName::TriangleAlert,
            ButtonKind::Secondary,
        ),
        ActionKind::Timeout => (
            "mod-act-timeout",
            Key::ModTimeOut,
            IconName::Clock,
            ButtonKind::Secondary,
        ),
        ActionKind::Removal => (
            "mod-act-remove",
            Key::ModRemove,
            IconName::Trash,
            ButtonKind::Secondary,
        ),
        ActionKind::Kick => (
            "mod-act-kick",
            Key::ModKick,
            IconName::LogOut,
            ButtonKind::Secondary,
        ),
        ActionKind::Ban => (
            "mod-act-ban",
            Key::ModBan,
            IconName::Ban,
            ButtonKind::Danger,
        ),
        ActionKind::Unknown => return None,
    };
    let ask = ModerationCenter::on_use(cx, move |this, window, cx| this.ask_act(kind, window, cx));
    Some(button(id, style, label, Some(face), busy, ask))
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
