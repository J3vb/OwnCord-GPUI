//! What the registration form says under its fields, and which field a
//! refusal is about.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::username_input::{MAX_USERNAME_CHARS, MIN_USERNAME_CHARS};
use owncord_ui::{Key, Text, TextField, Theme};

use super::{FormError, MIN_PASSWORD_CHARS, RegisterDialog, username_error_text};

impl RegisterDialog {
    /// The field that `e` is about.
    pub(super) fn field_of(&self, e: FormError) -> &TextField {
        match e {
            FormError::Username(_) | FormError::Field(Key::UsernameRequired) => &self.username,
            FormError::PasswordTooShort | FormError::Field(Key::PasswordRequired) => &self.password,
            FormError::Field(Key::InviteRequired) => &self.invite,
            // The address: empty, or of a server that takes nobody.
            FormError::Field(_) => &self.host,
        }
    }

    pub(super) fn hint(text: SharedString, bad: bool, cx: &App) -> gpui::Div {
        let t = Theme::of(cx);
        let color = if bad {
            t.colors.text_danger
        } else {
            t.colors.text_muted
        };
        div()
            .when(bad, |d| d.debug_selector(|| "register-hint-bad".into()))
            .mt(px(6.))
            .text_size(t.text.xs)
            .text_color(color)
            .child(text)
    }

    pub(super) fn username_hint(&self, cx: &App) -> AnyElement {
        match self.error {
            Some(FormError::Username(e)) => {
                let why = username_error_text(e).resolve();
                self.reveal.mark(Self::hint(why, true, cx))
            }
            _ => Self::hint(
                Text::new(Key::UsernameHint)
                    .arg("min", MIN_USERNAME_CHARS.to_string())
                    .arg("max", MAX_USERNAME_CHARS.to_string())
                    .resolve(),
                false,
                cx,
            ),
        }
        .into_any_element()
    }

    pub(super) fn password_hint(&self, cx: &App) -> AnyElement {
        let (key, bad) = match self.error {
            Some(FormError::PasswordTooShort) => (Key::PasswordTooShort, true),
            _ => (Key::PasswordHint, false),
        };
        let text = Text::new(key).arg("min", MIN_PASSWORD_CHARS.to_string());
        let hint = Self::hint(text.resolve(), bad, cx);
        if bad { self.reveal.mark(hint) } else { hint }.into_any_element()
    }
}
