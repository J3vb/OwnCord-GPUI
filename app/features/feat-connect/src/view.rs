//! The sign-in screen. Its look follows the current client's sign-in form
//! (J3vb/OwnCord `Client/src/styles/login.css`: `.form-container`,
//! `.form-logo`, `.form-label`, `.form-input`, `.btn-primary`,
//! `.error-banner`, `.totp-*`) without the background animations, which
//! would draw frames while idle (B7). The code step follows
//! `docs/design.md` UI-02 and the certificate prompt UI-03.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::SecretString;
use owncord_ui::chrome::TopBar;
use owncord_ui::theme::MONO_FONT;
use owncord_ui::{Button, ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme};
use owncord_viewmodel::ViewModels;

use crate::backend::{ConnectBackend, SignInRequest, SignedInfo, StepTask};
use crate::cert::CertificateCard;
use crate::flow::{ConnectFlow, Next, Stage};

actions!(
    connect,
    [
        /// Leaves the code form for the sign-in form.
        CancelTotp
    ]
);

/// The key context of the sign-in screen.
pub const CONNECT_CONTEXT: &str = "ConnectScreen";

/// Registers the screen's key bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CancelTotp, Some(CONNECT_CONTEXT))]);
}

/// The sign-in screen.
pub struct ConnectView {
    flow: ConnectFlow,
    host: TextField,
    username: TextField,
    password: TextField,
    code: TextField,
    backend: Rc<dyn ConnectBackend>,
    models: Entity<ViewModels>,
    overlay: Entity<OverlayHost>,
    cert: Option<Entity<CertificateCard>>,
    step: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ConnectView {
    /// The screen over `backend`, writing the new session into `models`.
    pub fn new(
        backend: Rc<dyn ConnectBackend>,
        models: Entity<ViewModels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = TextField::new(Text::new(Key::HostPlaceholder), false, window, cx);
        let username = TextField::new(Text::new(Key::UsernameLabel), false, window, cx);
        let password = TextField::new(Text::new(Key::PasswordLabel), true, window, cx);
        let code = TextField::new(Text::new(Key::TotpPlaceholder), false, window, cx);
        let on_form = |this: &mut Self, ev, window: &mut Window, cx: &mut Context<Self>| {
            if ev == FieldEvent::Submit {
                this.submit(window, cx);
            }
        };
        let subs = vec![
            host.subscribe(window, cx, on_form),
            username.subscribe(window, cx, on_form),
            password.subscribe(window, cx, on_form),
            code.subscribe(window, cx, |this, ev, window, cx| match ev {
                FieldEvent::Submit => this.submit_code(window, cx),
                FieldEvent::Changed => this.code_changed(window, cx),
            }),
        ];
        host.focus(window, cx);
        Self {
            flow: ConnectFlow::new(),
            host,
            username,
            password,
            code,
            backend,
            models,
            overlay: cx.new(OverlayHost::new),
            cert: None,
            step: None,
            _subscriptions: subs,
        }
    }

    /// The state machine (tests).
    pub fn flow(&self) -> &ConnectFlow {
        &self.flow
    }

    /// Replaces the code field's text (tests).
    pub fn set_code_for_test(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.code.set_value(code.to_owned(), window, cx);
    }

    /// The certificate prompt shown, if any (tests).
    pub fn certificate_card(&self) -> Option<Entity<CertificateCard>> {
        self.cert.clone()
    }

    /// Submits the sign-in form (Enter in a field, or the button).
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.value(cx);
        let username = self.username.value(cx);
        let password = self.password.value(cx);
        if !self.flow.submit(&host, &username, &password) {
            cx.notify();
            return;
        }
        let request = SignInRequest {
            address: host.trim().to_owned(),
            username: username.trim().to_owned(),
            password: SecretString::from(password.to_string()),
        };
        let task = self.backend.sign_in(request, cx);
        self.run(task, window, cx);
    }

    fn submit_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.value(cx);
        if !self.flow.submit_totp(&code) {
            cx.notify();
            return;
        }
        let task = self
            .backend
            .verify_totp(SecretString::from(code.trim().to_owned()), cx);
        self.run(task, window, cx);
    }

    /// UI-02: a 6-digit code submits by itself after the sixth digit; a
    /// recovery code waits for Enter or Verify.
    fn code_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.stage() == &Stage::Totp && is_six_digits(&self.code.value(cx)) {
            self.submit_code(window, cx);
        }
    }

    fn cancel_totp(&mut self, _: &CancelTotp, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.stage() == &Stage::Totp && self.flow.back_to_form() {
            self.backend.abandon();
            self.code.set_value("", window, cx);
            self.password.focus(window, cx);
            cx.notify();
        }
    }

    /// The user trusts the prompted certificate.
    pub fn trust_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A changed certificate needs its tick box first (TLS-5), whoever
        // calls this.
        let changed = matches!(self.flow.stage(), Stage::Certificate(p) if p.previous.is_some());
        let ticked = self.cert.as_ref().map(|c| c.read(cx).can_accept());
        if ticked == Some(false) || (changed && ticked.is_none()) {
            return;
        }
        if let Some(fingerprint) = self.flow.trust() {
            self.cert = None;
            self.overlay.update(cx, |o, cx| o.clear(cx));
            let task = self.backend.trust_certificate(fingerprint, cx);
            self.run(task, window, cx);
        }
    }

    /// The user refused the prompted certificate.
    pub fn reject_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.back_to_form() {
            self.cert = None;
            self.backend.abandon();
            self.overlay.update(cx, |o, cx| o.clear(cx));
            self.host.focus(window, cx);
            cx.notify();
        }
    }

    fn run(&mut self, task: StepTask, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        // Replacing the task drops (cancels) any older step.
        self.step = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| this.finish(result, window, cx))
                .ok();
        }));
    }

    fn finish(
        &mut self,
        result: Result<crate::backend::BackendStep, owncord_client::types::FailureKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step = None;
        let next = self.flow.finish(result);
        // A code is used once: back on the form, the field starts empty.
        if !matches!(self.flow.stage(), Stage::Totp | Stage::Verifying) {
            self.code.set_value("", window, cx);
        }
        match next {
            Next::RetryConnect => {
                let task = self.backend.retry_connect(cx);
                self.run(task, window, cx);
            }
            Next::Connected(info) => self.connected(info, window, cx),
            Next::GaveUp => self.backend.abandon(),
            Next::Show => self.show_stage(window, cx),
        }
        cx.notify();
    }

    fn show_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.flow.stage().clone() {
            Stage::Totp => self.code.focus(window, cx),
            Stage::Certificate(prompt) => {
                let me = cx.entity().downgrade();
                let card = cx.new(|cx| CertificateCard::new(prompt, me.clone(), window, cx));
                let on_dismiss = Box::new(move |window: &mut Window, cx: &mut App| {
                    me.update(cx, |v, cx| v.reject_certificate(window, cx)).ok();
                });
                self.overlay.update(cx, |o, cx| {
                    o.push(card.clone().into(), Some(on_dismiss), window, cx)
                });
                let safe = card.read(cx).safe_button();
                window.focus(&safe, cx);
                self.cert = Some(card);
            }
            _ => {}
        }
    }

    fn connected(&mut self, info: SignedInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.password.set_value("", window, cx);
        self.code.set_value("", window, cx);
        let models = self.models.read(cx);
        let (servers, navigator) = (models.servers.clone(), models.navigator.clone());
        servers.update(cx, |s, cx| {
            let mut changed = s.signed_in(&info.server, &info.server, info.session);
            if let Some(name) = &info.user_name {
                changed |= s.set_user_name(info.session, name);
            }
            if changed {
                cx.notify();
            }
        });
        navigator.update(cx, |n, cx| {
            if n.open_server(info.session) {
                cx.notify();
            }
        });
    }

    fn field(
        &self,
        label: Key,
        field: &TextField,
        id: &'static str,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .mb(t.space.s4)
            .child(
                div()
                    .mb(px(6.))
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(label).resolve().to_uppercase()),
            )
            .child(field.render(id.into()))
    }

    fn code_field(&self, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .mb(t.space.s4)
            .child(
                div()
                    .mb(px(6.))
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::TotpLabel).resolve().to_uppercase()),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .child(self.code.render("totp".into())),
            )
    }

    fn error_banner(&self, cx: &App) -> Option<AnyElement> {
        let key = self.flow.error()?;
        let t = Theme::of(cx);
        Some(
            div()
                .id("connect-error")
                .mb(t.space.s4)
                .px(px(14.))
                .py(px(12.))
                .rounded(t.radius.sm)
                .bg(t.colors.red.opacity(0.12))
                .text_size(t.text.sm)
                .text_color(t.colors.text_danger)
                .child(Text::new(key).resolve())
                .into_any_element(),
        )
    }

    fn logo(&self, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .mb(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .size(px(56.))
                    .mb(t.space.s3)
                    .rounded(t.radius.lg)
                    .bg(t.colors.accent),
            )
            .child(
                div()
                    .text_size(t.text.display)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    // Product name, never translated.
                    .child(SharedString::new_static("OwnCord")),
            )
            .child(
                div()
                    .mt(t.space.s1)
                    .text_size(t.text.md)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::SignInSubtitle).resolve()),
            )
    }

    fn sign_in_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match self.flow.stage() {
            Stage::SigningIn | Stage::Trusting => Key::SigningIn,
            Stage::SigningOut => Key::SigningOut,
            _ => Key::SignInTitle,
        };
        let busy = self.flow.is_busy();
        div()
            .id("sign-in-form")
            .child(self.logo(cx))
            .children(self.error_banner(cx))
            .child(self.field(Key::HostLabel, &self.host, "host", cx))
            .child(self.field(Key::UsernameLabel, &self.username, "username", cx))
            .child(self.field(Key::PasswordLabel, &self.password, "password", cx))
            .child(
                Button::new("sign-in", ButtonKind::Primary, Text::new(label))
                    .large()
                    .full_width()
                    .loading(busy)
                    .on_click({
                        let me = cx.entity().downgrade();
                        move |window, cx| {
                            me.update(cx, |v, cx| v.submit(window, cx)).ok();
                        }
                    }),
            )
            .into_any_element()
    }

    fn totp_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::of(cx);
        let busy = self.flow.stage() == &Stage::Verifying;
        let label = if busy {
            Key::TotpVerifying
        } else {
            Key::TotpVerify
        };
        let me = cx.entity().downgrade();
        let me2 = me.clone();
        div()
            .id("totp-form")
            .child(
                div()
                    .mx_auto()
                    .mb(px(20.))
                    .size(px(64.))
                    .rounded_full()
                    .bg(t.colors.accent),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .mb(px(6.))
                    .text_size(t.text.xxl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::TotpTitle).resolve()),
            )
            .child(
                div()
                    .mb(t.space.s6)
                    .text_size(t.text.md)
                    .text_color(t.colors.text_muted)
                    .text_center()
                    .child(Text::new(Key::TotpDescription).resolve()),
            )
            .children(self.error_banner(cx))
            .child(self.code_field(cx))
            .child(
                Button::new("totp-verify", ButtonKind::Primary, Text::new(label))
                    .large()
                    .full_width()
                    .loading(busy)
                    .on_click(move |window, cx| {
                        me.update(cx, |v, cx| v.submit_code(window, cx)).ok();
                    }),
            )
            .child(
                div().mt(t.space.s2).child(
                    Button::new("totp-cancel", ButtonKind::Ghost, Text::new(Key::TotpBack))
                        .full_width()
                        .disabled(busy)
                        .on_click(move |window, cx| {
                            me2.update(cx, |v, cx| v.cancel_totp(&CancelTotp, window, cx))
                                .ok();
                        }),
                ),
            )
            .into_any_element()
    }
}

fn is_six_digits(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

impl Render for ConnectView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let (bg, fg, bar_bg, bar_h, form_w) = (
            t.colors.bg_primary,
            t.colors.text_normal,
            t.colors.bg_tertiary,
            t.layout.top_bar_height,
            t.layout.form_width,
        );
        let content = match self.flow.stage() {
            Stage::Totp | Stage::Verifying => self.totp_form(cx),
            _ => self.sign_in_form(cx),
        };
        div()
            .id("connect-screen")
            .key_context(CONNECT_CONTEXT)
            .on_action(cx.listener(Self::cancel_totp))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .child(TopBar::new().h(bar_h).bg(bar_bg))
            .child(
                div()
                    .id("connect-panel")
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(40.))
                    .overflow_y_scroll()
                    .child(div().w_full().max_w(form_w).child(content)),
            )
            .when(self.overlay.read(cx).depth() > 0, |d| {
                d.child(self.overlay.clone())
            })
    }
}
