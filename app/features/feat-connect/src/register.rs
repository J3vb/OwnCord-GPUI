//! The register dialog (`docs/design.md` UI-44): server address, username,
//! password and, where the server asks for one, an invite code. How the
//! server takes registrations is asked when the address settles, and again
//! with a certificate prompt before anything is sent. Texts and rules come
//! from the current client (J3vb/OwnCord `Client/src/i18n/connect.ts` and
//! `Client/src/features/connection/login-form/`).

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::platform::deep_link::{InviteInput, invite_input};
use owncord_client::types::{RegistrationMode, SecretString};
use owncord_client::username_input::{
    MAX_USERNAME_CHARS, MAX_USERNAME_MARKS, MIN_USERNAME_CHARS, UsernameError, check_new_username,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, Reveal, Text, TextField, Theme, retention_text,
};

use crate::backend::{RegisterForm, Registrations};
use crate::flow::{Job, Stage};
use crate::servers::{error_text, footer, frame, label};
use crate::view::ConnectView;

/// The fewest characters of a new password, as the server's own rule.
pub const MIN_PASSWORD_CHARS: usize = 8;
/// How long the address stands still before the server is asked.
pub const HOST_SETTLE: Duration = Duration::from_millis(500);

/// The text for a username that breaks a rule.
pub fn username_error_text(e: UsernameError) -> Text {
    let max = |key, n: usize| Text::new(key).arg("max", n.to_string());
    match e {
        UsernameError::Reserved => Text::new(Key::UsernameReserved),
        UsernameError::Invisible => Text::new(Key::UsernameInvisible),
        UsernameError::Start => Text::new(Key::UsernameStart),
        UsernameError::Char => Text::new(Key::UsernameChars),
        UsernameError::MarkPlacement => Text::new(Key::UsernameMarkPlacement),
        UsernameError::MarkStack => max(Key::UsernameMarkStack, MAX_USERNAME_MARKS),
        _ => {
            max(Key::UsernameLength, MAX_USERNAME_CHARS).arg("min", MIN_USERNAME_CHARS.to_string())
        }
    }
}

/// What the form holds, checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    /// A field is missing or wrong, named by its text.
    Field(Key),
    /// The username breaks a rule.
    Username(UsernameError),
    /// The password is too short.
    PasswordTooShort,
}

/// A form that may be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The username as the server keeps it.
    pub username: String,
    /// The invite, where the server asks for one.
    pub invite: Option<InviteInput>,
}

/// Checks the typed form; `mode` is `None` until the server was asked, and
/// then only what does not depend on it is checked.
///
/// # Errors
///
/// The first problem, in field order.
pub fn check_form(
    host: &str,
    username: &str,
    password: &str,
    invite: &str,
    mode: Option<RegistrationMode>,
) -> Result<Checked, FormError> {
    if host.trim().is_empty() {
        return Err(FormError::Field(Key::HostRequired));
    }
    if username.trim().is_empty() {
        return Err(FormError::Field(Key::UsernameRequired));
    }
    let username = check_new_username(username).map_err(FormError::Username)?;
    if password.is_empty() {
        return Err(FormError::Field(Key::PasswordRequired));
    }
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(FormError::PasswordTooShort);
    }
    let invite = match mode {
        Some(RegistrationMode::Closed) => {
            return Err(FormError::Field(Key::RegistrationClosedNotice));
        }
        Some(m) if m.needs_invite() => {
            Some(invite_input(invite).ok_or(FormError::Field(Key::InviteRequired))?)
        }
        // An open server ignores a code: it is not sent.
        _ => None,
    };
    Ok(Checked { username, invite })
}

/// The dialog.
pub struct RegisterDialog {
    screen: WeakEntity<ConnectView>,
    host: TextField,
    username: TextField,
    password: TextField,
    invite: TextField,
    /// The invite field as last read for the server its link names.
    invite_read: SharedString,
    /// The address asked and what it answered.
    asked: Option<(String, Registrations)>,
    /// The address of the running (or last) quiet question.
    asking: String,
    question: Option<Task<()>>,
    error: Option<FormError>,
    /// Shows the reason of a refusal in a window too low for the form.
    reveal: Reveal,
    /// The fields as `error` found them. The kit reports a change after each
    /// Enter, also when the text stayed as it was; that one keeps the error.
    refused: [SharedString; 4],
    /// The registration waits for an admin.
    received: bool,
    /// The one button left then.
    to_sign_in: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl RegisterDialog {
    /// A dialog answering to `screen`, starting with the address `host` and
    /// the invite code `invite`.
    pub fn new(
        screen: &gpui::Entity<ConnectView>,
        host: &str,
        invite_code: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = [
            TextField::new(Text::new(Key::HostPlaceholder), false, window, cx)
                .sensitive(window, cx),
            TextField::new(Text::new(Key::UsernameLabel), false, window, cx),
            TextField::new(Text::new(Key::PasswordLabel), true, window, cx),
            TextField::new(Text::new(Key::InviteCodeLabel), false, window, cx),
        ];
        let mut subscriptions: Vec<Subscription> = fields
            .iter()
            .map(|f| f.subscribe(window, cx, Self::on_field))
            .collect();
        subscriptions.push(cx.observe(screen, |_, _, cx| cx.notify()));
        let [host_field, username, password, invite] = fields;
        host_field.set_value(host.to_owned(), window, cx);
        invite.set_value(invite_code.to_owned(), window, cx);
        let mut this = Self {
            screen: screen.downgrade(),
            host: host_field,
            username,
            password,
            invite,
            invite_read: SharedString::default(),
            to_sign_in: cx.focus_handle(),
            asked: None,
            asking: String::new(),
            question: None,
            error: None,
            reveal: Reveal::default(),
            refused: Default::default(),
            received: false,
            _subscriptions: subscriptions,
        };
        // A link chose the server of an invite: it is asked once the user
        // goes on.
        if invite_code.is_empty() {
            this.ask_server(Duration::ZERO, window, cx);
        }
        this
    }

    fn on_field(&mut self, ev: FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            FieldEvent::Submit => self.submit(window, cx),
            FieldEvent::Changed => {
                if self.refused != self.values(cx) {
                    self.error = None;
                }
                self.follow_link(window, cx);
                self.ask_server(HOST_SETTLE, window, cx);
                cx.notify();
            }
        }
    }

    /// An invite is good at one server: a newly pasted link that names it
    /// puts it in the address field.
    fn follow_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.invite.value(cx);
        if typed == self.invite_read {
            return;
        }
        let link = invite_input(&typed);
        self.invite_read = typed;
        if let (Some(link), Some(screen)) = (&link, self.screen.upgrade()) {
            screen.read(cx).backend().vouch(link);
        }
        let link = link.and_then(|i| i.host);
        if let Some(host) = link
            && !self
                .host
                .value(cx)
                .trim()
                .eq_ignore_ascii_case(host.as_str())
        {
            self.host.set_value(host.as_str().to_owned(), window, cx);
        }
    }

    /// Notes how the server at `host` takes registrations. A closed one
    /// leaves only the address field, which then has the focus.
    fn answered(
        &mut self,
        host: String,
        found: Registrations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.asked = Some((host, found));
        if found.mode == RegistrationMode::Closed && !self.host.is_focused(window, cx) {
            self.host.focus(window, cx);
        }
        cx.notify();
    }

    /// Asks a newly typed address quietly how it takes registrations, after
    /// `wait`.
    fn ask_server(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.value(cx).trim().to_owned();
        if host == self.asking {
            return;
        }
        self.asking.clone_from(&host);
        self.asked = None;
        if host.is_empty() {
            self.question = None;
            return;
        }
        // Replacing the task drops an older question.
        self.question = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let Ok(Some(answer)) = this.update(cx, |d, cx| {
                d.screen
                    .update(cx, |v, cx| v.backend().registrations(&host, cx))
                    .ok()
            }) else {
                return;
            };
            let Some(found) = answer.await else {
                return;
            };
            this.update_in(cx, |d, window, cx| {
                if d.host.value(cx).trim() == host {
                    d.answered(host, found, window, cx);
                }
            })
            .ok();
        }));
    }

    fn values(&self, cx: &App) -> [SharedString; 4] {
        [&self.host, &self.username, &self.password, &self.invite].map(|f| f.value(cx))
    }

    /// The field that takes the focus when the dialog opens: the first one
    /// still empty.
    pub fn first_field(&self, cx: &App) -> TextField {
        if self.host.value(cx).trim().is_empty() {
            self.host.clone()
        } else {
            self.username.clone()
        }
    }

    /// The field that `e` is about.
    fn field_of(&self, e: FormError) -> &TextField {
        match e {
            FormError::Username(_) | FormError::Field(Key::UsernameRequired) => &self.username,
            FormError::PasswordTooShort | FormError::Field(Key::PasswordRequired) => &self.password,
            FormError::Field(Key::InviteRequired) => &self.invite,
            // The address: empty, or of a server that takes nobody.
            FormError::Field(_) => &self.host,
        }
    }

    /// The address and username typed.
    pub fn who(&self, cx: &App) -> (SharedString, SharedString) {
        let trimmed = |f: &TextField| SharedString::from(f.value(cx).trim().to_owned());
        (trimmed(&self.host), trimmed(&self.username))
    }

    /// How the server takes registrations, once it answered.
    pub fn registrations(&self) -> Option<Registrations> {
        self.asked.as_ref().map(|(_, r)| *r)
    }

    /// The form's own error, if any (tests).
    pub fn error(&self) -> Option<FormError> {
        self.error
    }

    /// Whether the registration waits for an admin.
    pub fn is_received(&self) -> bool {
        self.received
    }

    /// The registration was taken and waits for an admin.
    pub fn received(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.password.clear_password(window, cx);
        self.invite.set_value("", window, cx);
        self.received = true;
        window.focus(&self.to_sign_in, cx);
        cx.notify();
    }

    /// What [`crate::ConnectBackend::look_up`] found at `host`: the form is
    /// checked again and sent when it is complete, unless the address was
    /// changed meanwhile.
    pub fn looked_up(
        &mut self,
        host: &str,
        found: Registrations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host.value(cx).trim() == host {
            self.answered(host.to_owned(), found, window, cx);
            self.submit(window, cx);
        }
    }

    /// Checks the form and sends it, asking the server first when it did not
    /// say yet how it takes registrations.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.screen.upgrade() else {
            return;
        };
        if self.received || screen.read(cx).flow().is_busy() {
            return;
        }
        let (host, username) = (self.host.value(cx), self.username.value(cx));
        let password = self.password.value(cx);
        let mode = self.registrations().map(|r| r.mode);
        let checked = check_form(&host, &username, &password, &self.invite.value(cx), mode);
        let Checked { username, invite } = match checked {
            Ok(checked) => checked,
            Err(e) => {
                self.error = Some(e);
                self.refused = self.values(cx);
                self.field_of(e).focus(window, cx);
                self.reveal.ask();
                cx.notify();
                return;
            }
        };
        self.error = None;
        let address = host.trim().to_owned();
        if mode.is_none() {
            screen.update(cx, |v, cx| v.look_up(&address, window, cx));
            return;
        }
        let keep = screen.read(cx).keep_choice_for(&address, cx);
        let form = RegisterForm {
            address,
            username,
            password: SecretString::from(password.to_string()),
            invite: invite.map(|i| SecretString::from(i.code.as_str().to_owned())),
            keep,
        };
        screen.update(cx, |v, cx| v.register(form, window, cx));
    }

    fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen.clone();
        window.defer(cx, move |window, cx| {
            screen.update(cx, |v, cx| v.cancel_dialog(window, cx)).ok();
        });
    }

    fn sign_in_instead(&self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen.clone();
        let (host, username) = self.who(cx);
        window.defer(cx, move |window, cx| {
            screen
                .update(cx, |v, cx| v.sign_in_instead(&host, &username, window, cx))
                .ok();
        });
    }

    /// Fills the fields (tests).
    pub fn fill(&mut self, fields: [&str; 4], window: &mut Window, cx: &mut Context<Self>) {
        let [host, username, password, invite] = fields;
        self.host.set_value(host.to_owned(), window, cx);
        self.username.set_value(username.to_owned(), window, cx);
        self.password.set_value(password.to_owned(), window, cx);
        self.invite.set_value(invite.to_owned(), window, cx);
        // Set, not typed: the fields do not say they changed.
        self.on_field(FieldEvent::Changed, window, cx);
    }

    fn notice(glyph: IconName, tint: Hsla, key: Key, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .debug_selector(|| "register-notice".into())
            .mt(t.space.s4)
            .p(t.space.s3)
            .rounded(t.radius.md)
            .bg(tint.opacity(0.12))
            .border_1()
            .border_color(tint.opacity(0.5))
            .flex()
            .gap(t.space.s3)
            .text_size(t.text.sm)
            .text_color(t.colors.text_normal)
            .child(
                div()
                    .flex_none()
                    .text_color(tint)
                    .child(icon(glyph).size(px(18.))),
            )
            .child(div().flex_1().min_w_0().child(Text::new(key).resolve()))
            .into_any_element()
    }

    fn hint(text: SharedString, bad: bool, cx: &App) -> gpui::Div {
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

    fn username_hint(&self, cx: &App) -> AnyElement {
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

    fn password_hint(&self, cx: &App) -> AnyElement {
        let (key, bad) = match self.error {
            Some(FormError::PasswordTooShort) => (Key::PasswordTooShort, true),
            _ => (Key::PasswordHint, false),
        };
        let text = Text::new(key).arg("min", MIN_PASSWORD_CHARS.to_string());
        let hint = Self::hint(text.resolve(), bad, cx);
        if bad { self.reveal.mark(hint) } else { hint }.into_any_element()
    }

    fn received_card(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let green = Theme::of(cx).colors.text_positive;
        frame(
            Key::RegisterTitle,
            vec![Self::notice(
                IconName::CircleCheck,
                green,
                Key::RegistrationReceived,
                cx,
            )],
            footer(cx).child(
                Button::new(
                    "register-to-sign-in",
                    ButtonKind::Primary,
                    Text::new(Key::SignInTitle),
                )
                .track_focus(&self.to_sign_in)
                .on_click(move |window, cx| {
                    me.update(cx, |d, cx| d.sign_in_instead(window, cx)).ok();
                }),
            ),
            &self.reveal,
            window,
            cx,
        )
    }
}

impl Render for RegisterDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.received {
            return self.received_card(window, cx);
        }
        let Some(screen) = self.screen.upgrade() else {
            return div().into_any_element();
        };
        let flow = screen.read(cx).flow();
        let busy = flow.is_busy();
        let lines = if self.error.is_none() && flow.job() == Job::Register {
            flow.error_lines()
        } else {
            match self.error {
                Some(FormError::Field(key)) => vec![Text::new(key).resolve()],
                _ => Vec::new(),
            }
        };
        if self.error.is_none() {
            self.reveal.follow(&lines);
        }
        let label_key = match flow.stage() {
            Stage::SigningOut => Key::SigningOut,
            _ if busy => Key::Registering,
            _ => Key::RegisterSubmit,
        };
        let found = self.registrations();
        let mode = found.map_or(RegistrationMode::Unknown, |r| r.mode);
        let closed = mode == RegistrationMode::Closed;
        let yellow = Theme::of(cx).colors.text_warning;
        let mut body = vec![
            label(Key::HostLabel, cx).into_any_element(),
            self.host.render("register-host".into()).into_any_element(),
        ];
        if closed {
            body.push(Self::notice(
                IconName::Lock,
                yellow,
                Key::RegistrationClosedNotice,
                cx,
            ));
        } else {
            body.extend([
                label(Key::UsernameLabel, cx).into_any_element(),
                self.username
                    .render("register-username".into())
                    .into_any_element(),
                self.username_hint(cx),
                label(Key::PasswordLabel, cx).into_any_element(),
                self.password
                    .render_password("register-password".into())
                    .into_any_element(),
                self.password_hint(cx),
            ]);
            if mode.needs_invite() {
                body.extend([
                    label(Key::InviteCodeLabel, cx).into_any_element(),
                    self.invite
                        .render("register-invite".into())
                        .into_any_element(),
                ]);
            }
            if mode == RegistrationMode::Approval {
                body.push(Self::notice(
                    IconName::UserCheck,
                    yellow,
                    Key::RegistrationApprovalNotice,
                    cx,
                ));
            }
            if let Some(days) = found.and_then(|r| r.retention_days) {
                body.push(Self::hint(retention_text(days).resolve(), false, cx).into_any_element());
            }
            body.extend(error_text(lines, &self.reveal, cx));
        }
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let submit = if closed {
            Key::RegistrationClosed
        } else {
            label_key
        };
        let buttons = footer(cx)
            .child(
                Button::new(
                    "register-cancel",
                    ButtonKind::Secondary,
                    Text::new(Key::Cancel),
                )
                .disabled(busy)
                .on_click(move |window, cx| {
                    me.update(cx, |d, cx| d.cancel(window, cx)).ok();
                }),
            )
            .child(
                Button::new("register-submit", ButtonKind::Primary, Text::new(submit))
                    .loading(busy)
                    .disabled(closed)
                    .on_click(move |window, cx| {
                        me2.update(cx, |d, cx| d.submit(window, cx)).ok();
                    }),
            );
        frame(Key::RegisterTitle, body, buttons, &self.reveal, window, cx)
    }
}
