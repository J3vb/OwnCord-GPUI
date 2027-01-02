//! The open appeal: the action it is about, what the member wrote, and the
//! decision.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use owncord_client::moderation::{ActionRow, AppealDetail, Decision, MAX_DECISION_CHARS};
use owncord_ui::components::body_text;
use owncord_ui::moderation_words::plain_line;
use owncord_ui::moderation_words::{kind_key, state_key};
use owncord_ui::{ButtonKind, Key, Text, Theme};

use crate::center::appeals::{AppealWrite, Standing, standing};
use crate::center::queue::Load;
use crate::center::words::{decision_key, overturn_key, overturned_key};
use crate::center::{Missing, ModerationCenter};
use crate::parts::{button, choices, facts, heading, hint_key, title, unsent, written, wrong};

/// The decisions, in the order they are drawn.
const DECISIONS: [(Decision, Key); 2] = [
    (Decision::Uphold, Key::ModUphold),
    (Decision::Overturn, Key::ModOverturn),
];

type Cx<'a> = Context<'a, ModerationCenter>;

impl ModerationCenter {
    /// The open appeal, top to bottom.
    pub(crate) fn appeal(&self, window: &Window, cx: &mut Cx) -> Vec<AnyElement> {
        let Some(queue) = self.appeals.clone() else {
            return Vec::new();
        };
        let q = queue.read(cx);
        let (Some(Load::Ready(a)), Some(me)) = (q.detail(), self.me) else {
            return Vec::new();
        };
        let (a, busy) = (a.clone(), q.writing());
        let kind = Text::new(kind_key(a.action.kind)).resolve();
        let mut out = vec![
            title(
                Text::new(Key::ModAppealTitle).arg("kind", kind).resolve(),
                cx,
            ),
            self.appeal_facts(&a, cx),
            heading(Key::ModAppealAction, cx),
            self.action_facts(&a.action, cx),
            heading(Key::ModAppealStatement, cx),
            if a.body.is_empty() {
                hint_key(Key::ModAppealNoStatement, cx)
            } else {
                written(&a.body, cx)
            },
        ];
        if let Some(report) = a.report_id.clone() {
            let open = Self::on_use(cx, move |this, window, cx| {
                this.open_report(&report, window, cx);
            });
            let t = *Theme::of(cx);
            out.push(heading(Key::ModAppealReport, cx));
            out.push(hint_key(Key::ModAppealReportHint, cx));
            out.push(
                div()
                    .mt(t.space.s2)
                    .flex()
                    .child(button(
                        "mod-appeal-report",
                        ButtonKind::Secondary,
                        Key::ModAppealOpenReport,
                        None,
                        false,
                        open,
                    ))
                    .into_any_element(),
            );
        }
        out.push(heading(Key::ModAppealDecision, cx));
        let stands = standing(&a, me);
        if matches!(stands, Standing::Nobody | Standing::Me) && a.action.actor_id == Some(me) {
            out.push(hint_key(Key::ModAppealOwnAction, cx));
        }
        out.push(match stands {
            Standing::Nobody => self.take_appeal(busy, cx),
            Standing::Me => self.decide_form(&a, busy, window, cx),
            Standing::Other => hint_key(Key::ModAppealTakenHint, cx),
            Standing::Decided(decision) => decided(&a, decision, cx),
            Standing::Withdrawn => hint_key(Key::ModWithdrawn, cx),
            Standing::Unknown => hint_key(Key::ModStateUnknown, cx),
        });
        let note = &self.decision_note;
        if stands != Standing::Me && !note.value(cx).trim().is_empty() {
            out.push(unsent(
                "mod-decision-note",
                note,
                Key::ModUnsentDecision,
                cx,
            ));
        }
        out
    }

    fn appeal_facts(&self, a: &AppealDetail, cx: &App) -> AnyElement {
        let names = self.names();
        let mut all = vec![
            (Key::ModAppealBy, names.both(a.appellant_id, None, cx)),
            (Key::ModFactStatus, Text::new(state_key(a.state)).resolve()),
            (
                Key::ModFactAssignee,
                match a.assignee_id {
                    None => Text::new(Key::ModFactNobody).resolve(),
                    who => names.short(who, cx),
                },
            ),
            (Key::ModFactSent, names.time(&a.created_at.0, cx)),
        ];
        if let Some(at) = &a.decided_at {
            all.push((Key::ModAppealDecidedBy, names.short(a.decided_by, cx)));
            all.push((Key::ModAppealDecidedAt, names.time(&at.0, cx)));
        }
        facts(all, cx)
    }

    fn action_facts(&self, a: &ActionRow, cx: &App) -> AnyElement {
        let names = self.names();
        let reason: SharedString = if a.reason.is_empty() {
            Text::new(Key::ModAppealNoReason).resolve()
        } else {
            body_text(&a.reason)
        };
        let mut all = vec![
            (Key::ModAppealActionBy, names.short(a.actor_id, cx)),
            (Key::ModAppealActionAt, names.time(&a.created_at.0, cx)),
            (Key::ModAppealActionReason, reason),
        ];
        match (&a.lifted_at, &a.expires_at) {
            (Some(at), _) => all.push((Key::ModAppealLifted, names.time(&at.0, cx))),
            (None, Some(at)) => all.push((Key::ModAppealUntil, names.time(&at.0, cx))),
            (None, None) => {}
        }
        if let Some(at) = &a.acknowledged_at {
            all.push((Key::ModAppealSeen, names.time(&at.0, cx)));
        }
        facts(all, cx)
    }

    fn send_appeal(&mut self, write: AppealWrite, cx: &mut Cx) {
        if let Some(q) = &self.appeals {
            self.send(q, write, cx);
        }
    }

    fn take_appeal(&self, busy: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let take = Self::on_use(cx, |this, _, cx| this.send_appeal(AppealWrite::Take, cx));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(t.space.s2)
            .child(hint_key(Key::ModAppealTakeHint, cx))
            .child(button(
                "mod-appeal-take",
                ButtonKind::Primary,
                Key::ModAppealTake,
                None,
                busy,
                take,
            ))
            .into_any_element()
    }

    fn decide_form(
        &self,
        a: &AppealDetail,
        busy: bool,
        window: &Window,
        cx: &mut Cx,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let me = cx.weak_entity();
        let pick: crate::parts::OnPick = Rc::new(move |i, _, cx| {
            me.update(cx, |this, cx| {
                this.decision = DECISIONS.get(i).map(|(d, _)| *d);
                this.missing = None;
                cx.notify();
            })
            .ok();
        });
        let chosen = DECISIONS
            .iter()
            .position(|(d, _)| Some(*d) == self.decision);
        let decide = Self::on_use(cx, |this, _, cx| this.decide(cx));
        let missing = match self.missing {
            Some(Missing::Decision) => Some(Text::new(Key::ModDecidePick)),
            Some(Missing::DecisionNote) => {
                Some(Text::new(Key::ModNoteTooLong).arg("max", MAX_DECISION_CHARS.to_string()))
            }
            _ => None,
        };
        div()
            .child(hint_key(Key::ModAppealMine, cx))
            .child(choices(
                "mod-decision",
                &DECISIONS.map(|(_, label)| label),
                &self.decision_focus,
                chosen,
                &pick,
                window,
                cx,
            ))
            .children(overturn_key(a.action.kind).map(|key| hint_key(key, cx)))
            .child(
                div()
                    .debug_selector(|| "mod-decision-note".into())
                    .my(t.space.s2)
                    .child(self.decision_note.render_area("mod-decision-field".into())),
            )
            .child(hint_key(Key::ModDecisionNoteHint, cx))
            .children(missing.map(|text| wrong("mod-decide-error", text, cx)))
            .child(
                div()
                    .mt(t.space.s2)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.s2)
                    .child(button(
                        "mod-decide",
                        ButtonKind::Primary,
                        Key::ModDecide,
                        None,
                        busy,
                        decide,
                    ))
                    .child(hint_key(Key::ModDecideHint, cx)),
            )
            .into_any_element()
    }

    fn decide(&mut self, cx: &mut Cx) {
        let note = plain_line(&self.decision_note.value(cx));
        self.missing = match self.decision {
            None => Some(Missing::Decision),
            Some(_) if note.chars().count() > MAX_DECISION_CHARS => Some(Missing::DecisionNote),
            Some(decision) => {
                self.send_appeal(AppealWrite::Decide(decision, note), cx);
                None
            }
        };
        cx.notify();
    }
}

/// How the appeal ended and what the member was told.
fn decided(a: &AppealDetail, decision: Decision, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let note = a.decision_note.as_deref().unwrap_or_default();
    let (told, note) = if note.is_empty() {
        (Key::ModDecisionNoNote, None)
    } else {
        (Key::ModDecisionSent, Some(body_text(note)))
    };
    let effect = overturned_key(a.action.kind).filter(|_| decision == Decision::Overturn);
    div()
        .debug_selector(|| "mod-decided".into())
        .flex()
        .flex_col()
        .gap(t.space.s1)
        .child(written(&Text::new(decision_key(decision)).resolve(), cx))
        .when_some(effect, |d, key| d.child(hint_key(key, cx)))
        .child(hint_key(told, cx))
        .children(note.map(|note| written(&note, cx)))
        .child(hint_key(Key::ModDecisionSeen, cx))
        .into_any_element()
}
