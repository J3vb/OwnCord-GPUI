//! The window that warns a member: a reason, which the member reads. What was
//! typed stays when the server refuses it.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Subscription, Window, div,
};
use owncord_client::moderation::MAX_REASON_CHARS;
use owncord_ui::dialog::{ActButton, buttons_of_act, error_line, frame, help, present_form};
use owncord_ui::moderation_words::plain_line;
use owncord_ui::{ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, ToastKind};

use crate::member::{Member, call, refused};
use crate::parts::field_label;
use crate::sending::{Sending, Sends, told};
use crate::{MemberActions, questions};

/// The window.
pub struct WarnDialog {
    actions: Rc<dyn MemberActions>,
    member: Member,
    reason: TextField,
    /// Where Enter in the field goes.
    act: ActButton,
    sending: Sending,
    _field: Subscription,
}

impl Sends for WarnDialog {
    fn sending(&mut self) -> &mut Sending {
        &mut self.sending
    }
}

impl WarnDialog {
    /// Opens the window on `host`.
    pub fn open(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn MemberActions>,
        member: Member,
        window: &mut Window,
        cx: &mut App,
    ) {
        let reason = TextField::bare(window, cx);
        let sending = Sending::new(host, window);
        let dialog = cx.new(|cx| {
            let _field = reason.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Submit => this.act.enter(window, cx),
                FieldEvent::Changed => this.typed(cx),
            });
            Self {
                actions,
                member,
                reason,
                act: ActButton::new(cx),
                sending,
                _field,
            }
        });
        present_form(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.reason.focus(window, cx));
    }

    fn checked(&self, cx: &App) -> Result<String, Text> {
        let reason = plain_line(&self.reason.value(cx));
        if reason.is_empty() {
            return Err(Text::new(Key::ModWarnReason));
        }
        if reason.chars().count() > MAX_REASON_CHARS {
            return Err(Text::new(Key::ModTooLong).arg("max", MAX_REASON_CHARS.to_string()));
        }
        Ok(reason)
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.sending.busy {
            return;
        }
        cx.notify();
        let reason = match self.checked(cx) {
            Ok(reason) => reason,
            Err(why) => {
                self.sending.error = Some(why);
                return;
            }
        };
        self.sending.start();
        let (user, who) = (self.member.user, self.member.name.clone());
        let answer = call(
            &self.actions,
            self.member.session,
            move |api| api.warn(user, reason),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let (kind, said) = match answer.await {
                Ok(()) => (
                    ToastKind::Success,
                    Text::new(Key::ModWarned).arg("username", who),
                ),
                Err(e) => (ToastKind::Error, Text::new(refused(e, Key::ModWarnFailed))),
            };
            told(&this, kind, said, cx);
        })
        .detach();
    }
}

impl Render for WarnDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        let asked = questions::warn(self.member.name.clone());
        let confirm = if self.sending.busy {
            Text::new(Key::BusySending)
        } else {
            asked.confirm
        };
        let error = self.sending.error.clone();
        (self.act.guard(frame(&t, asked.title)))
            .debug_selector(|| "mod-warn".into())
            .children(asked.lines.into_iter().map(|line| help(&t, line)))
            .child(field_label(Key::ModReason, cx))
            .child(
                div()
                    .debug_selector(|| "mod-warn-reason".into())
                    .child(self.reason.render("mod-warn-reason-field".into())),
            )
            .children(error.map(|e| error_line(&t, "mod-warn-error", e)))
            .child(buttons_of_act(
                &t,
                "mod-warn",
                (ButtonKind::Primary, confirm),
                (self.sending.busy, false),
                &self.act,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.send(cx)).ok();
                },
            ))
    }
}
