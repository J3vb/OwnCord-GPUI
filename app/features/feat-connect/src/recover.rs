//! The account recovery dialog (`docs/design.md` UI-45): the username, a
//! recovery kit secret or a credential from the server owner, and the new
//! password. The server is the one in the sign-in form. Texts come from the
//! current client (J3vb/OwnCord `Client/src/i18n/recover.ts`).

use gpui::{
    App, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    WeakEntity, Window, div, px,
};
use owncord_client::types::SecretString;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, Reveal, Text, TextField, Theme};

use crate::backend::RecoverForm;
use crate::flow::{Job, Stage};
use crate::register::MIN_PASSWORD_CHARS;
use crate::servers::{error_text, footer, frame, label};
use crate::view::ConnectView;

/// The dialog.
pub struct RecoverDialog {
    screen: WeakEntity<ConnectView>,
    /// The server the form names.
    host: SharedString,
    username: TextField,
    secret: TextField,
    password: TextField,
    error: Option<Key>,
    /// Shows the reason of a refusal in a window too low for the form.
    reveal: Reveal,
    /// The fields as `error` found them. The kit reports a change after each
    /// Enter, also when the text stayed as it was; that one keeps the error.
    refused: [SharedString; 3],
    _subscriptions: Vec<Subscription>,
}

impl RecoverDialog {
    /// A dialog answering to `screen` for the server `host`, starting with
    /// `username`.
    pub fn new(
        screen: &gpui::Entity<ConnectView>,
        host: SharedString,
        username: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = [
            TextField::new(Text::new(Key::UsernameLabel), false, window, cx),
            TextField::new(Text::new(Key::RecoverSecretPlaceholder), false, window, cx)
                .sensitive(window, cx),
            TextField::new(Text::new(Key::RecoverPasswordLabel), true, window, cx),
        ];
        let mut subscriptions: Vec<Subscription> = fields
            .iter()
            .map(|f| f.subscribe(window, cx, Self::on_field))
            .collect();
        subscriptions.push(cx.observe(screen, |_, _, cx| cx.notify()));
        let [name, secret, password] = fields;
        name.set_value(username.to_owned(), window, cx);
        Self {
            screen: screen.downgrade(),
            host,
            username: name,
            secret,
            password,
            error: None,
            reveal: Reveal::default(),
            refused: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    fn on_field(&mut self, ev: FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            FieldEvent::Submit => self.submit(window, cx),
            FieldEvent::Changed => {
                if self.error.is_some() && self.refused != self.values(cx) {
                    self.error = None;
                    cx.notify();
                }
            }
        }
    }

    fn values(&self, cx: &App) -> [SharedString; 3] {
        [&self.username, &self.secret, &self.password].map(|f| f.value(cx))
    }

    /// The field that takes the focus when the dialog opens.
    pub fn first_field(&self, cx: &App) -> TextField {
        if self.username.value(cx).trim().is_empty() {
            self.username.clone()
        } else {
            self.secret.clone()
        }
    }

    /// The server and the username typed.
    pub fn who(&self, cx: &App) -> (SharedString, SharedString) {
        let name = SharedString::from(self.username.value(cx).trim().to_owned());
        (self.host.clone(), name)
    }

    /// The form's own error, if any (tests).
    pub fn error(&self) -> Option<Key> {
        self.error
    }

    /// Checks the form and sends it.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.screen.upgrade() else {
            return;
        };
        if screen.read(cx).flow().is_busy() {
            return;
        }
        let username = self.username.value(cx).trim().to_owned();
        let secret = self.secret.value(cx).trim().to_owned();
        let password = self.password.value(cx);
        let wrong = if username.is_empty() {
            Some((Key::UsernameRequired, &self.username))
        } else if secret.is_empty() {
            Some((Key::RecoverSecretRequired, &self.secret))
        } else if password.chars().count() < MIN_PASSWORD_CHARS {
            Some((Key::PasswordTooShort, &self.password))
        } else {
            None
        };
        self.error = wrong.map(|(error, _)| error);
        if let Some((_, field)) = wrong {
            field.focus(window, cx);
            self.reveal.ask();
            self.refused = self.values(cx);
            cx.notify();
            return;
        }
        let form = RecoverForm {
            address: self.host.to_string(),
            username,
            secret: SecretString::from(secret),
            new_password: SecretString::from(password.to_string()),
            keep: screen.read(cx).keep_choice_for(&self.host, cx),
        };
        screen.update(cx, |v, cx| v.recover(form, window, cx));
    }

    /// Fills the fields (tests).
    pub fn fill(&self, fields: [&str; 3], window: &mut Window, cx: &mut App) {
        let [username, secret, password] = fields;
        self.username.set_value(username.to_owned(), window, cx);
        self.secret.set_value(secret.to_owned(), window, cx);
        self.password.set_value(password.to_owned(), window, cx);
    }

    fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen.clone();
        window.defer(cx, move |window, cx| {
            screen.update(cx, |v, cx| v.cancel_dialog(window, cx)).ok();
        });
    }
}

impl Render for RecoverDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(screen) = self.screen.upgrade() else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let flow = screen.read(cx).flow();
        let busy = flow.is_busy();
        let min = |key| {
            Text::new(key)
                .arg("min", MIN_PASSWORD_CHARS.to_string())
                .resolve()
        };
        let lines = match self.error {
            Some(key) => vec![min(key)],
            None if flow.job() == Job::Recover => flow.error_lines(),
            None => Vec::new(),
        };
        let submit = match flow.stage() {
            Stage::SigningOut => Key::SigningOut,
            _ if busy => Key::Recovering,
            _ => Key::RecoverSubmit,
        };
        let muted = |text: SharedString| {
            div()
                .mt(px(6.))
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(text)
                .into_any_element()
        };
        let mut body = vec![
            muted(Text::new(Key::RecoverDescription).resolve()),
            label(Key::UsernameLabel, cx).into_any_element(),
            self.username
                .render("recover-username".into())
                .into_any_element(),
            label(Key::RecoverSecretLabel, cx).into_any_element(),
            div()
                .font_family(MONO_FONT)
                .child(self.secret.render("recover-secret".into()))
                .into_any_element(),
            label(Key::RecoverPasswordLabel, cx).into_any_element(),
            self.password
                .render_password("recover-password".into())
                .into_any_element(),
            muted(min(Key::PasswordHint)),
        ];
        self.reveal.follow(&lines);
        body.extend(error_text(lines, &self.reveal, cx));
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let buttons = footer(cx)
            .child(
                // Once sent it cannot be taken back: leaving would hide how
                // it ended.
                Button::new(
                    "recover-cancel",
                    ButtonKind::Secondary,
                    Text::new(Key::Cancel),
                )
                .disabled(busy)
                .on_click(move |window, cx| {
                    me.update(cx, |d, cx| d.cancel(window, cx)).ok();
                }),
            )
            .child(
                Button::new("recover-submit", ButtonKind::Primary, Text::new(submit))
                    .loading(busy)
                    .on_click(move |window, cx| {
                        me2.update(cx, |d, cx| d.submit(window, cx)).ok();
                    }),
            );
        frame(Key::RecoverTitle, body, buttons, &self.reveal, window, cx)
    }
}
