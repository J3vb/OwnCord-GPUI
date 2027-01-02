//! The user's appeals under their moderation history: where each one stands,
//! taking one back, and how appeals work.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{ActionKind, ModerationError, QueueState};
use owncord_client::standing::OwnAction;
use owncord_ui::components::body_text;
use owncord_ui::moderation_words::kind_key;
use owncord_ui::{ButtonKind, ConfirmDialog, Key, Question, Text, Theme, Toast, ToastKind};

use super::Standing;
use super::parts::{line, quiet, small_button};
use crate::fold::fold_line;
use crate::questions;

impl Standing {
    /// What the user should know before an appeal, folded away: it matters
    /// when they appeal, not on every visit.
    pub(super) fn rules(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let head = fold_line(
            "standing-rules",
            self.rules_open,
            &self.rules_focus,
            window,
            cx,
        )
        .child(Text::new(Key::StandRules).resolve())
        .on_click(cx.listener(|this, _, _, cx| {
            this.rules_open = !this.rules_open;
            cx.notify();
        }));
        let body = self
            .rules_open
            .then(|| [Key::StandAppealRules, Key::StandNotAppealed].map(|key| quiet(key, cx)));
        div()
            .child(head)
            .children(body.into_iter().flatten())
            .into_any_element()
    }

    /// The appeals whose action is erased: they stand on their own.
    pub(super) fn orphans(&self, history: &[OwnAction], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let of_a_row = |id: &str| {
            let mut refs = history.iter().filter_map(|a| a.appeal.as_ref());
            refs.any(|a| a.id == id)
        };
        let all = self.appeals.rows.iter().flatten();
        all.filter(|a| a.action_kind == ActionKind::Unknown && !of_a_row(&a.id))
            .map(|a| {
                div()
                    .py(px(8.))
                    .child(line(Text::new(Key::StandAppealErased).resolve(), false, cx))
                    .child(self.appeal(&a.id, a.state, (a.action_kind, &a.created_at.0), cx))
                    .into_any_element()
            })
            .collect()
    }

    /// The appeal `id` under what it is about. Its own row has the dates
    /// and the answer; without it the state still shows.
    pub(super) fn appeal(
        &self,
        id: &str,
        state: QueueState,
        about: (ActionKind, &str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let own = self.appeals.rows.iter().flatten().find(|a| a.id == id);
        let state = own.map_or(state, |a| a.state);
        let runs = matches!(state, QueueState::Open | QueueState::Assigned);
        let title = Text::new(match state {
            QueueState::Open => Key::StandAppealOpen,
            QueueState::Assigned => Key::StandAppealAssigned,
            QueueState::Upheld => Key::StandAppealUpheld,
            QueueState::Overturned => Key::StandAppealOverturned,
            QueueState::Withdrawn => Key::StandAppealWithdrawn,
            _ => Key::StandAppealUnknown,
        });
        let title = match state {
            QueueState::Unknown => title,
            _ => Text::new(Key::StandAppealState).arg("state", title.resolve()),
        };
        let mut lines = Vec::new();
        if let Some(own) = own {
            lines.push(self.with_time(Key::StandAppealFiled, &own.created_at.0, cx));
            if let Some(at) = &own.decided_at {
                lines.push(self.with_time(Key::StandAppealDecided, &at.0, cx));
            }
            if let Some(note) = own.decision_note.as_ref().filter(|n| !n.is_empty()) {
                let note = body_text(note);
                lines.push(Text::new(Key::StandAppealNote).arg("note", note).resolve());
            }
        }
        if state == QueueState::Overturned && about.0 == ActionKind::Removal {
            lines.push(Text::new(Key::StandAppealRemoval).resolve());
        }
        let refused = self.refused.as_ref().filter(|(of, _)| of == id);
        let (kind, at) = about;
        let question = questions::withdraw_appeal(kind_name(kind), self.time(at, cx));
        let (me, appeal) = (cx.weak_entity(), id.to_owned());
        let busy = self.withdrawing.is_some();
        let sending = self.withdrawing.as_deref() == Some(id);
        div()
            .mt(px(6.))
            .px(px(10.))
            .py(px(8.))
            .border_l_2()
            .border_color(if runs { c.text_link } else { c.border_control })
            .bg(c.bg_tertiary)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(title.resolve()),
                    )
                    .children(lines.into_iter().map(|l| line(l, false, cx)))
                    .children(refused.map(|(_, key)| {
                        div()
                            .debug_selector(|| "standing-withdraw-error".into())
                            .text_size(t.text.xs)
                            .text_color(c.text_danger)
                            .child(Text::new(*key).resolve())
                    })),
            )
            .when(runs, |d| {
                d.child(small_button(
                    format!("standing-withdraw-{id}"),
                    Key::StandWithdraw.or_busy(sending, Key::BusyWithdrawing),
                    busy,
                    move |window, cx| {
                        let (id, question) = (appeal.clone(), question.clone());
                        me.update(cx, |this, cx| this.ask_withdraw(id, question, window, cx))
                            .ok();
                    },
                ))
            })
            .into_any_element()
    }

    fn ask_withdraw(
        &mut self,
        id: String,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (me, session) = (cx.weak_entity(), self.session);
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "standing-withdraw",
            question,
            ButtonKind::Primary,
            move |_, cx| {
                me.update(cx, |this, cx| {
                    if this.session == session {
                        this.withdraw(id.clone(), cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
        dialog.update(cx, |d, cx| {
            d.set_cancel_label(Text::new(Key::StandWithdrawKeep), cx);
        });
    }

    fn withdraw(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| self.withdrawing.is_none()) else {
            return;
        };
        self.withdrawing = Some(id.clone());
        self.refused = None;
        let (session, appeal) = (self.session, id.clone());
        let call = async move { api.withdraw(appeal).await };
        let answer = crate::ask_or(&*self.actions, ModerationError::Failed, call, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.session != session {
                    return;
                }
                this.withdrawing = None;
                this.refused = match answer {
                    Ok(()) => {
                        let done = Text::new(Key::StandWithdrawDone);
                        Toast::new(ToastKind::Success, done).show(cx);
                        None
                    }
                    Err(ModerationError::Changed | ModerationError::Gone) => {
                        Some((id, Key::StandWithdrawClosed))
                    }
                    Err(_) => Some((id, Key::StandWithdrawFailed)),
                };
                this.read_own(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// The name of what an appeal is about; its action may be erased.
fn kind_name(kind: ActionKind) -> SharedString {
    let key = match kind {
        ActionKind::Unknown => Key::StandKindErased,
        kind => kind_key(kind),
    };
    Text::new(key).resolve()
}
