//! The fields of the open report that act on the reported person, as the
//! current client's forms: a warning and a timeout are sent from here, and a
//! removal, sign-out or ban asks first.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Subscription, Window, div, px,
};
use owncord_client::moderation::{Act, ActionKind, MAX_REASON_CHARS, ReportDetail};
use owncord_client::types::UserId;
use owncord_ui::kit::IconName;
use owncord_ui::moderation_words::plain_line;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, MenuItem, Text, TextField, Theme, Toast,
    ToastKind,
};
use owncord_viewmodel::now_unix;

use super::report_view::Cx;
use crate::center::ModerationCenter;
use crate::center::queue::Load;
use crate::center::reports::{Holder, Offers, ReportWrite, offers};
use crate::member::lengths::{UNITS, other_length};
use crate::parts::{button, field_label, heading, hint, hint_key, wrong};
use crate::questions;

/// What is typed for an action, until it is sent or another report is opened.
pub(crate) struct ActForm {
    warn: TextField,
    timeout: TextField,
    enforce: TextField,
    amount: TextField,
    /// The place in [`UNITS`].
    unit: usize,
    error: Option<Text>,
    _fields: [Subscription; 4],
}

impl ActForm {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<ModerationCenter>) -> Self {
        let warn = TextField::bare(window, cx);
        let timeout = TextField::bare(window, cx);
        let enforce = TextField::bare(window, cx);
        let amount = TextField::new(Text::new(Key::ModLengthNumber), false, window, cx);
        let _fields = [&warn, &timeout, &enforce, &amount].map(|field| {
            field.subscribe(window, cx, |this: &mut ModerationCenter, ev, _, cx| {
                if matches!(ev, FieldEvent::Changed) && this.act.error.take().is_some() {
                    cx.notify();
                }
            })
        });
        Self {
            warn,
            timeout,
            enforce,
            amount,
            unit: 0,
            error: None,
            _fields,
        }
    }

    /// Empties what `act` was sent with; with none, everything.
    pub(crate) fn clear(&mut self, act: Option<Act>, window: &mut Window, cx: &mut App) {
        self.error = None;
        let fields: &[&TextField] = match act {
            None => &[&self.warn, &self.timeout, &self.enforce, &self.amount],
            Some(Act::Warn) => &[&self.warn],
            Some(Act::TimeOut(_)) => &[&self.timeout, &self.amount],
            Some(Act::Remove | Act::Kick | Act::Ban) => &[&self.enforce],
        };
        for field in fields {
            field.set_value("", window, cx);
        }
    }
}

impl ModerationCenter {
    /// The actions that are offered, and the running timeout.
    pub(super) fn actions_form(
        &self,
        r: &ReportDetail,
        mine: Holder,
        busy: bool,
        cx: &mut Cx,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let Some(me) = self.me else { return Vec::new() };
        let may = self.offered(r, me, cx);
        let lift = may.lift.clone().zip(r.subject_id);
        if may.acts.is_empty() && !may.removed && lift.is_none() {
            return Vec::new();
        }
        let mut out = vec![heading(Key::ModActions, cx)];
        if mine == Holder::Me && r.subject_id.is_some() {
            let as_high = self.stands_as_high(r, cx);
            let key = [Key::ModActionsHint, Key::ModAsHigh][usize::from(as_high)];
            out.push(hint_key(key, cx));
        }
        if may.acts.contains(&ActionKind::Warning) {
            out.push(self.warn_form(busy, cx));
        }
        if may.acts.contains(&ActionKind::Timeout) {
            out.push(self.timeout_form(busy, cx));
        }
        if let Some((end, subject)) = lift {
            let until = Text::new(Key::ModTimeoutRuns).arg("time", self.names().time(&end, cx));
            out.push(hint(until.resolve(), cx));
            let lift = Self::on_use(cx, move |this, _, cx| {
                this.send_report(ReportWrite::LiftTimeout(subject), cx);
            });
            let face = None;
            out.push(
                row(cx)
                    .child(button(
                        "mod-lift",
                        ButtonKind::Secondary,
                        Key::ModLiftTimeout,
                        face,
                        busy,
                        lift,
                    ))
                    .into_any_element(),
            );
        }
        if may.removed {
            out.push(hint_key(Key::ModRemoved, cx));
        }
        out.extend(self.enforce_form(&may, busy, cx));
        if let Some(error) = self.act.error.clone() {
            out.push(wrong("mod-act-error", error, cx));
        }
        vec![
            div()
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .children(out)
                .into_any_element(),
        ]
    }

    fn warn_form(&self, busy: bool, cx: &mut Cx) -> AnyElement {
        let send = Self::on_use(cx, |this, _, cx| this.warn(cx));
        form(cx)
            .child(field_label(Key::ModWarnLabel, cx))
            .child(field(
                "mod-warn-reason",
                self.act.warn.render("mod-warn-field".into()),
            ))
            .child(row(cx).child(button(
                "mod-act-warn",
                ButtonKind::Secondary,
                Key::ModWarnIssue,
                Some(IconName::TriangleAlert),
                busy,
                send,
            )))
            .into_any_element()
    }

    fn timeout_form(&self, busy: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let send = Self::on_use(cx, |this, _, cx| this.time_out(cx));
        let me = cx.weak_entity();
        let units = UNITS.iter().enumerate().map(|(i, (label, _))| {
            let me = me.clone();
            MenuItem::new(Text::new(*label), move |_, cx| {
                me.update(cx, |this, cx| {
                    this.act.unit = i;
                    this.act.error = None;
                    cx.notify();
                })
                .ok();
            })
            .picked(i == self.act.unit)
        });
        let unit = Button::new(
            "mod-timeout-unit",
            ButtonKind::Secondary,
            Text::new(UNITS[self.act.unit].0),
        )
        .caret()
        .with_menu(units.collect());
        form(cx)
            .child(field_label(Key::ModTimeoutLabel, cx))
            .child(field(
                "mod-timeout-reason",
                self.act.timeout.render("mod-timeout-field".into()),
            ))
            .child(hint_key(Key::ModReasonHint, cx))
            .child(field_label(Key::ModLength, cx))
            .child(
                div()
                    .flex()
                    .gap(t.space.s2)
                    .child(
                        field(
                            "mod-timeout-amount",
                            self.act.amount.render("mod-amount-field".into()),
                        )
                        .w(px(110.)),
                    )
                    .child(field("mod-timeout-unit", unit)),
            )
            .child(row(cx).child(button(
                "mod-act-timeout",
                ButtonKind::Secondary,
                Key::ModTimeOut,
                Some(IconName::Clock),
                busy,
                send,
            )))
            .into_any_element()
    }

    fn enforce_form(&self, may: &Offers, busy: bool, cx: &mut Cx) -> Option<AnyElement> {
        let buttons: Vec<_> = (may.acts.iter())
            .filter_map(|kind| enforce_button(*kind, busy, cx))
            .collect();
        (!buttons.is_empty()).then(|| {
            form(cx)
                .child(field_label(Key::ModEnforceLabel, cx))
                .child(field(
                    "mod-enforce-reason",
                    self.act.enforce.render("mod-enforce-field".into()),
                ))
                .child(hint_key(Key::ModEnforceHint, cx))
                .child(row(cx).children(buttons))
                .into_any_element()
        })
    }

    /// The reason in `field`, when it is not too long.
    fn reason(&mut self, field: &TextField, cx: &mut Cx) -> Option<String> {
        let reason = plain_line(&field.value(cx));
        if reason.chars().count() > MAX_REASON_CHARS {
            let long = Text::new(Key::ModTooLong).arg("max", MAX_REASON_CHARS.to_string());
            self.refuse(long, cx);
            return None;
        }
        Some(reason)
    }

    fn refuse(&mut self, why: Text, cx: &mut Cx) {
        self.act.error = Some(why);
        cx.notify();
    }

    fn warn(&mut self, cx: &mut Cx) {
        let field = self.act.warn.clone();
        match self.reason(&field, cx) {
            Some(reason) if reason.is_empty() => self.refuse(Text::new(Key::ModWarnReason), cx),
            Some(reason) => self.send_report(ReportWrite::Act(Act::Warn, reason), cx),
            None => {}
        }
    }

    fn time_out(&mut self, cx: &mut Cx) {
        let amount = self.act.amount.value(cx);
        let Some(seconds) = other_length(&amount, UNITS[self.act.unit].1) else {
            self.refuse(Text::new(Key::ModLengthInvalid), cx);
            return;
        };
        let field = self.act.timeout.clone();
        if let Some(reason) = self.reason(&field, cx) {
            self.send_report(ReportWrite::Act(Act::TimeOut(seconds), reason), cx);
        }
    }

    /// Asks before `kind` is done to the member of the open report.
    fn ask_enforce(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Cx) {
        let act = match kind {
            ActionKind::Removal => Act::Remove,
            ActionKind::Kick => Act::Kick,
            ActionKind::Ban => Act::Ban,
            ActionKind::Warning | ActionKind::Timeout | ActionKind::Unknown => return,
        };
        let field = self.act.enforce.clone();
        let Some(reason) = self.reason(&field, cx) else {
            return;
        };
        let q = self.reports.read(cx);
        let Some(Load::Ready(r)) = q.detail() else {
            return;
        };
        let row = (q.rows().ready()).and_then(|rows| rows.iter().find(|row| row.id == r.id));
        let listed = row.map(|r| r.subject_name.as_str());
        let name = self.names().both(r.subject_id, listed, cx);
        let (me, id) = (cx.weak_entity(), r.id.clone());
        let Some(asked) = questions::act(kind, name) else {
            return;
        };
        let send = move |_: &mut Window, cx: &mut App| {
            let write = ReportWrite::Act(act, reason.clone());
            let sent = me.update(cx, |this, cx| {
                // The report or the user's rights may have changed meanwhile.
                let may = this.may_still(&id, kind, cx);
                if may {
                    this.send_report(write, cx);
                }
                may
            });
            if matches!(sent, Ok(false)) {
                Toast::new(ToastKind::Error, Text::new(Key::ModNotSent)).show(cx);
            }
        };
        ConfirmDialog::ask(
            &self.overlay.clone(),
            "mod-confirm",
            asked,
            ButtonKind::Danger,
            send,
            window,
            cx,
        );
    }

    /// Whether `kind` is still offered on the report `id`.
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
}

pub(super) fn row(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div().flex().flex_wrap().items_center().gap(t.space.s2)
}

/// One action: its label, its field and its button under each other.
fn form(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div().flex().flex_col().gap(t.space.s1).mt(t.space.s2)
}

fn field(id: &'static str, child: impl IntoElement) -> gpui::Div {
    div().debug_selector(move || id.into()).child(child)
}

/// The button that asks about `kind`; `None` for one that is not asked about.
fn enforce_button(kind: ActionKind, busy: bool, cx: &mut Cx) -> Option<AnyElement> {
    let (id, label, face, style) = match kind {
        ActionKind::Removal => (
            "mod-act-remove",
            Key::ModRemoveReported,
            IconName::Trash,
            ButtonKind::Secondary,
        ),
        ActionKind::Kick => (
            "mod-act-kick",
            Key::ModKickEvery,
            IconName::LogOut,
            ButtonKind::Secondary,
        ),
        ActionKind::Ban => (
            "mod-act-ban",
            Key::ModBanMember,
            IconName::Ban,
            ButtonKind::Danger,
        ),
        ActionKind::Warning | ActionKind::Timeout | ActionKind::Unknown => return None,
    };
    let ask = ModerationCenter::on_use(cx, move |this, window, cx| {
        this.ask_enforce(kind, window, cx);
    });
    Some(button(id, style, label, Some(face), busy, ask))
}
