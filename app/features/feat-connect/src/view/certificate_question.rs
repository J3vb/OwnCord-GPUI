//! When the question about a server's certificate opens (D-484): never over
//! somebody's typing. A question whose answer comes while the user types in
//! the form waits until the form's fields are left, and one that comes while
//! the public servers are shown until the form is back; signing in asks it
//! too.

use std::time::Duration;

use gpui::{App, Context, SharedString, Task, Window};
use owncord_client::platform::server_key_of;
use owncord_ui::{CertPrompt, TextField};

use super::ConnectView;
use crate::flow::Stage;

/// How long the form's fields are left before a waiting question opens: the
/// click that took the focus, or Tab on its way back, ends first.
const FIELDS_LEFT: Duration = Duration::from_millis(300);

/// The question of the sign-in form.
#[derive(Default)]
pub(super) struct CertificateQuestion {
    /// The server is being asked, or the question waits for the fields to be
    /// left.
    pub(super) task: Option<Task<()>>,
    /// The address it was last about.
    pub(super) address: SharedString,
    /// The user typed in the form since a server was picked.
    pub(super) typing: bool,
    /// What the server showed while the user typed or the form was away.
    waiting: Option<CertPrompt>,
}

impl CertificateQuestion {
    /// A step starts, which asks by itself.
    pub(super) fn drop_it(&mut self) {
        self.task = None;
        self.waiting = None;
    }
}

impl ConnectView {
    fn form_fields(&self) -> [&TextField; 3] {
        [&self.host, &self.username, &self.password]
    }

    /// Asks the user about the certificate of the form's server when it is
    /// not trusted yet. Whoever is faster and signs in gets the question
    /// from the sign-in.
    pub(super) fn ask_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address: SharedString = self.host.value(cx).trim().to_owned().into();
        let Some(key) = server_key_of(&address) else {
            return;
        };
        let open = self.models.read(cx).signed_in_to(key.as_str(), cx);
        if open.is_some() || self.sign_in_blocked() || self.flow.stage() != &Stage::Form {
            return;
        }
        self.question.address = address.clone();
        self.question.waiting = None;
        let answer = self.backend.certificate(&address, cx);
        self.question.task = Some(cx.spawn_in(window, async move |this, cx| {
            let Some(prompt) = answer.await else {
                return;
            };
            this.update_in(cx, |v, window, cx| {
                if v.question.typing || v.browsing() {
                    v.question.waiting = Some(prompt);
                    v.field_left(window, cx);
                } else {
                    v.show_question(prompt, window, cx);
                }
            })
            .ok();
        }));
    }

    /// A question that waits opens once the form's fields are left, unless
    /// the user only went on to another one.
    pub(super) fn field_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.question.waiting.is_none() {
            return;
        }
        self.question.task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FIELDS_LEFT).await;
            this.update_in(cx, |v, window, cx| {
                if !v.in_fields(window, cx)
                    && !v.browsing()
                    && let Some(prompt) = v.question.waiting.take()
                {
                    v.show_question(prompt, window, cx);
                }
            })
            .ok();
        }));
    }

    fn in_fields(&self, window: &Window, cx: &App) -> bool {
        (self.form_fields().iter()).any(|f| f.is_focused(window, cx))
    }

    /// Opens the question while the form still shows the server it is about.
    fn show_question(&mut self, prompt: CertPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let there = self.shown && self.overlay.read(cx).depth() == 0;
        let same = self.host.value(cx).trim() == self.question.address.as_ref();
        if there && same && self.flow.ask(prompt) {
            self.show_stage(window, cx);
            cx.notify();
        }
    }
}
