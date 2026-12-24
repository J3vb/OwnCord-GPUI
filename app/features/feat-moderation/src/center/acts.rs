//! The buttons of the open report that act on the reported person, and the
//! window each opens.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement, ParentElement as _, Styled as _, Task, Window, div};
use owncord_client::moderation::{ActionKind, ReportDetail};
use owncord_client::types::UserId;
use owncord_ui::kit::IconName;
use owncord_ui::{ButtonKind, Key, Text, Theme};
use owncord_viewmodel::now_unix;

use super::report_view::Cx;
use crate::center::ModerationCenter;
use crate::center::queue::Load;
use crate::center::reports::{Holder, Offers, ReportWrite, offers};
use crate::center::words::report_refused;
use crate::member::act_dialog::ActDialog;
use crate::parts::{button, heading, hint, hint_key};

impl ModerationCenter {
    /// The actions, or why there are none.
    pub(super) fn act_buttons(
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
}

pub(super) fn row(cx: &App) -> gpui::Div {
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
