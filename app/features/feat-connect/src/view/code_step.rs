//! The code step (UI-02) beside the server list, which stays in use: what
//! ends the step, and where the keyboard goes meanwhile.

use gpui::{App, Context, SharedString, Window};
use owncord_client::platform::server_key_of;
use owncord_ui::streamer;
use owncord_viewmodel::OnConnect;

use super::ConnectView;
use crate::flow::Stage;

impl ConnectView {
    /// Whether the form, and with it the step under way, is about the saved
    /// server `key`.
    fn is_about(&self, key: &str, cx: &App) -> bool {
        server_key_of(&self.host.value(cx)).is_some_and(|k| k.as_str() == key)
    }

    /// The name of the server that asks for the code.
    pub fn code_server(&self, cx: &App) -> SharedString {
        match self.servers.iter().find(|s| self.is_about(&s.key, cx)) {
            Some(s) => streamer::server_name(s.shown_name(), &s.key, cx),
            None => {
                let host = self.host.value(cx);
                streamer::server_name(&host, &host, cx)
            }
        }
    }

    /// Gives up on the code step. Returns whether it was open.
    pub(super) fn leave_code_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.flow.stage() != &Stage::Totp || !self.flow.back_to_form() {
            return false;
        }
        self.code_wait = None;
        self.backend.abandon(cx);
        self.code.set_value("", window, cx);
        cx.notify();
        true
    }

    /// The user goes on with the saved server `key`: a sign-in to another one
    /// ends. Returns whether the form is free now.
    pub(super) fn go_on_with(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.flow.stage() == &Stage::Form {
            return true;
        }
        if self.is_about(key, cx) {
            if self.flow.stage() == &Stage::Totp {
                self.code.focus(window, cx);
            }
            return false;
        }
        self.leave_code_step(window, cx) || self.stop_sign_in(window, cx)
    }

    /// The sign-in screen was opened for `wish` while a code is asked for:
    /// that step ends, unless the wish is to sign in to the same server.
    /// Returns whether the wish is still to be done.
    pub(super) fn goes_before_code(
        &mut self,
        wish: &OnConnect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match wish {
            OnConnect::SignIn(to) => self.go_on_with(&to.server, window, cx),
            _ => self.leave_code_step(window, cx) || self.flow.stage() == &Stage::Form,
        }
    }

    /// The server `key` is gone or has another address: a code asked for
    /// there leads nowhere.
    pub(super) fn server_gone(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_about(key, cx) {
            self.leave_code_step(window, cx);
        }
    }

    /// The keyboard goes to the code while one is asked for, or to the
    /// address.
    pub(super) fn focus_step(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = match self.flow.stage() {
            Stage::Totp => &self.code,
            _ => &self.host,
        };
        field.focus(window, cx);
    }
}
