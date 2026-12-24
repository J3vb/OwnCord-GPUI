//! "Password required" (UI-59): the dialog for a voice channel with a
//! password. The server asks for it by refusing the join
//! (`VoiceCall::password_ask`); a wrong one is said in place, and the call
//! held meanwhile goes on.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::types::SecretString;
use owncord_ui::{FieldEvent, Key, OverlayHost, Text, TextField, Theme};
use owncord_viewmodel::{PasswordProblem, VoiceCall};

use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present};

/// The server's longest channel password; a longer one is wrong for sure.
const MAX_PASSWORD_CHARS: usize = 64;

/// The line under the field for `problem`.
fn problem_text(problem: PasswordProblem) -> Text {
    Text::new(match problem {
        PasswordProblem::Wrong => Key::VoicePasswordWrong,
        PasswordProblem::TooManyTries => Key::VoicePasswordTooMany,
        PasswordProblem::NoAnswer => Key::VoiceJoinNoAnswer,
    })
}

/// The dialog. It shows `VoiceCall::password_ask`, closes when that is
/// gone, and ends it when it closes itself.
pub(crate) struct VoicePasswordDialog {
    voice: Entity<VoiceCall>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    field: TextField,
    _subscriptions: [gpui::Subscription; 3],
}

impl VoicePasswordDialog {
    /// Opens the dialog over `shell`'s overlay.
    pub(crate) fn open(shell: &ServerShell, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let (chat, host) = (Rc::clone(&shell.chat), shell.overlay.clone());
        let voice = shell.models.read(cx).voice.clone();
        let field = TextField::new(Text::new(Key::VoicePasswordField), true, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let typed = field.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Submit => this.submit(cx),
                // The button follows whether anything is typed.
                FieldEvent::Changed => cx.notify(),
            });
            let asked = cx.observe(&voice, |this, voice, cx| {
                if voice.read(cx).password_ask().is_none() {
                    close_later(&this.host, cx.entity_id(), this.window, cx);
                }
                cx.notify();
            });
            // Escape, Cancel or a click beside it.
            let gone = cx.on_release(|this, cx| {
                let waits = this.voice.update(cx, |v, _| v.password_closed());
                if let Some((session, channel)) = waits {
                    this.chat.cancel_voice_join(session, channel, cx);
                }
            });
            Self {
                voice,
                chat,
                host: host.downgrade(),
                window: handle,
                field,
                _subscriptions: [typed, asked, gone],
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.field.focus(window, cx);
        });
        dialog
    }

    /// Enter or Join: sends the join with the typed password.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let password = self.field.value(cx);
        let Some(ask) = self.voice.read(cx).password_ask().filter(|a| !a.sent) else {
            return;
        };
        if password.is_empty() {
            return;
        }
        let possible = password.chars().count() <= MAX_PASSWORD_CHARS;
        let sent = possible
            && self.chat.join_voice_with_password(
                ask.session,
                ask.channel,
                SecretString::from(password.to_string()),
                cx,
            );
        self.voice.update(cx, |v, cx| {
            if possible {
                v.password_sent(sent);
            } else {
                v.password_impossible();
            }
            cx.notify();
        });
    }
}

impl Render for VoicePasswordDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let ask = self.voice.read(cx).password_ask();
        let name = ask
            .and_then(|a| self.voice.read(cx).name_of(a.session, a.channel))
            .map_or_else(
                || Text::new(Key::VoiceChannelUnnamed).resolve(),
                |n| SharedString::from(n.to_string()),
            );
        let sent = ask.is_some_and(|a| a.sent);
        let (cancel, join) = (cx.entity().downgrade(), cx.entity().downgrade());
        let host = self.host.clone();
        let window = self.window;
        frame(&t, Text::new(Key::VoicePasswordTitle))
            .debug_selector(|| "voice-password".into())
            .child(help(
                &t,
                Text::new(Key::VoicePasswordHelp).arg("channel", name),
            ))
            .child(
                div()
                    .mt(t.space.s2)
                    .mb(t.space.s2)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::VoicePasswordField).resolve().to_uppercase()),
            )
            .child(
                div()
                    .debug_selector(|| "voice-password-field".into())
                    .child(self.field.render_password("voice-password-input".into())),
            )
            .when_some(ask.and_then(|a| a.problem), |d, p| {
                d.child(error_line(&t, "voice-password-error", problem_text(p)))
            })
            .child(buttons(
                &t,
                "voice-password",
                Text::new(Key::VoicePasswordJoin),
                !self.field.value(cx).is_empty(),
                sent,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, cx.entity_id(), window, cx)));
                },
                move |_, cx| {
                    drop(join.update(cx, |d, cx| d.submit(cx)));
                },
            ))
    }
}
