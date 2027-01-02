//! The window that gives a member another nickname on the server, or none.
//! What was typed stays when the server refuses it.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use owncord_client::moderation::ModerationError;
use owncord_ui::dialog::{buttons, error_line, footer, frame, help, present_form};
use owncord_ui::moderation_words::plain_line;
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, ToastKind,
};

use crate::MemberActions;
use crate::member::{Member, call, refused};
use crate::parts::field_label;
use crate::sending::{Sending, Sends, told};

/// Longest nickname, in characters.
const MAX_NICKNAME_CHARS: usize = 32;

/// The window.
pub struct NicknameDialog {
    actions: Rc<dyn MemberActions>,
    member: Member,
    /// There is a nickname to take away.
    has_one: bool,
    name: TextField,
    sending: Sending,
    _field: Subscription,
}

impl Sends for NicknameDialog {
    fn sending(&mut self) -> &mut Sending {
        &mut self.sending
    }
}

impl NicknameDialog {
    /// Opens the window on `host`; `now` is the nickname the member has.
    pub fn open(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn MemberActions>,
        member: Member,
        now: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = TextField::new(Text::new(Key::ModNicknameNone), false, window, cx);
        name.set_value(now.unwrap_or_default().to_owned(), window, cx);
        let sending = Sending::new(host, window);
        let dialog = cx.new(|cx| {
            let _field = name.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Submit => this.submit(cx),
                FieldEvent::Changed => this.typed(cx),
            });
            Self {
                actions,
                member,
                has_one: now.is_some(),
                name,
                sending,
                _field,
            }
        });
        present_form(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.name.focus_all(window, cx));
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = plain_line(&self.name.value(cx));
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.chars().count() > MAX_NICKNAME_CHARS {
            let max = MAX_NICKNAME_CHARS.to_string();
            self.sending.error = Some(Text::new(Key::ModNicknameTooLong).arg("max", max));
            cx.notify();
            return;
        }
        // An empty field takes it away, as Reset does.
        self.send((!name.is_empty()).then_some(name), cx);
    }

    fn send(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if self.sending.busy {
            return;
        }
        cx.notify();
        self.sending.start();
        let (user, done) = (
            self.member.user,
            if name.is_some() {
                Key::ModNicknameChanged
            } else {
                Key::ModNicknameRemoved
            },
        );
        let who = self.member.name.clone();
        let answer = call(
            &self.actions,
            self.member.session,
            move |api| api.rename(user, name),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let (kind, said) = match answer.await {
                Ok(()) => (ToastKind::Success, Text::new(done).arg("username", who)),
                Err(ModerationError::Invalid) => {
                    (ToastKind::Error, Text::new(Key::ModNicknameInvalid))
                }
                Err(e) => (
                    ToastKind::Error,
                    Text::new(refused(e, Key::ModNicknameFailed)),
                ),
            };
            told(&this, kind, said, cx);
        })
        .detach();
    }
}

impl Render for NicknameDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, save, reset) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let title = Text::new(Key::ModNicknameTitle).arg("name", self.member.name.clone());
        let resets = self.has_one.then(|| {
            div().debug_selector(|| "mod-nickname-reset".into()).child(
                Button::new(
                    "mod-nickname-reset",
                    ButtonKind::Ghost,
                    Text::new(Key::ModNicknameReset),
                )
                .disabled(self.sending.busy)
                .on_click(move |_, cx| {
                    reset.update(cx, |d, cx| d.send(None, cx)).ok();
                }),
            )
        });
        frame(&t, title)
            .debug_selector(|| "mod-nickname".into())
            .child(help(&t, Text::new(Key::ModNicknameBody)))
            .child(field_label(Key::ModNickname, cx))
            .child(
                div()
                    .debug_selector(|| "mod-nickname-name".into())
                    .child(self.name.render("mod-nickname-field".into())),
            )
            .children((self.sending.error.clone()).map(|e| error_line(&t, "mod-nickname-error", e)))
            .child(
                footer(&t)
                    .justify_between()
                    .child(div().children(resets))
                    .child(
                        buttons(
                            &t,
                            "mod-nickname",
                            Text::new(
                                Key::ModNicknameSave.or_busy(self.sending.busy, Key::BusySaving),
                            ),
                            true,
                            self.sending.busy,
                            move |_, cx| {
                                cancel.update(cx, |d, cx| d.close(cx)).ok();
                            },
                            move |_, cx| {
                                save.update(cx, |d, cx| d.submit(cx)).ok();
                            },
                        )
                        .m_0()
                        .p_0(),
                    ),
            )
    }
}
