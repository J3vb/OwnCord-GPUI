//! The Remember password and Auto connect tick boxes of the form: what they
//! start with, and who gets what they say. Auto connect alone keeps the
//! session and never the password (D-537).

use gpui::{App, Context};
use owncord_client::SavedServer;
use owncord_client::platform::server_key_of;
use owncord_ui::{Key, Text, Toast, ToastKind, streamer};

use super::ConnectView;
use crate::backend::KeepChoice;

/// What the boxes start with for `server`: its own setting, or Auto connect
/// where nobody signed in on this PC yet.
fn first_choice(server: Option<&SavedServer>) -> KeepChoice {
    match server.filter(|s| !s.accounts.is_empty() || s.remembered.is_some()) {
        Some(s) => KeepChoice {
            remember: s.password_of().is_some(),
            auto_login: s.auto_login,
        },
        None => KeepChoice {
            remember: false,
            auto_login: true,
        },
    }
}

impl ConnectView {
    /// The Remember password and Auto connect tick boxes (tests).
    pub fn login_choices(&self) -> (bool, bool) {
        (self.boxes.remember, self.boxes.auto_login)
    }

    /// The form is about `server` now, one without an account here when
    /// `None`. A box the user ticked or cleared stays.
    pub(super) fn follow_server(&mut self, server: Option<&SavedServer>, cx: &mut Context<Self>) {
        if !self.boxes_chosen {
            self.boxes = first_choice(server);
        }
        self.check_store(cx);
    }

    /// The address in the form changed, so the boxes may too: they show what
    /// a sign-in would send now.
    pub(super) fn follow_address(&mut self, cx: &mut Context<Self>) {
        let key = server_key_of(&self.host.value(cx));
        let server = (self.servers.iter())
            .find(|s| key.as_ref().is_some_and(|k| k.as_str() == s.key))
            .cloned();
        self.follow_server(server.as_ref(), cx);
        cx.notify();
    }

    /// The form is about to name `address`: what the user set for another
    /// server is not for that one.
    pub(super) fn leave_boxes_of_another(&mut self, address: &str, cx: &App) {
        if self.names_another(address, cx) {
            self.boxes_chosen = false;
        }
    }

    /// Whether the form is about another server than `address`.
    fn names_another(&self, address: &str, cx: &App) -> bool {
        let form = server_key_of(&self.host.value(cx));
        form.is_some() && form != server_key_of(address)
    }

    /// Ticks or clears Remember password.
    pub fn set_remember(&mut self, on: bool, cx: &mut Context<Self>) {
        self.boxes.remember = on;
        self.choose_boxes(cx);
    }

    /// Ticks or clears Auto connect.
    pub fn set_auto_login(&mut self, on: bool, cx: &mut Context<Self>) {
        self.boxes.auto_login = on;
        self.choose_boxes(cx);
    }

    /// Keeps nothing: there is no place for it on this PC.
    pub(super) fn keep_nothing(&mut self, cx: &mut Context<Self>) {
        self.boxes = KeepChoice::default();
        self.choose_boxes(cx);
    }

    fn choose_boxes(&mut self, cx: &mut Context<Self>) {
        self.boxes_chosen = true;
        self.check_store(cx);
        cx.notify();
    }

    /// Whether something is to be kept of the next sign-in.
    pub(super) fn keeps_something(&self) -> bool {
        self.boxes != KeepChoice::default()
    }

    /// What the two boxes on the form say, for a dialog that sends to
    /// `address`. When the form is about another server, what they would
    /// start with there.
    pub(crate) fn keep_choice_for(&self, address: &str, cx: &App) -> KeepChoice {
        if !self.names_another(address, cx) {
            return self.boxes;
        }
        let to = server_key_of(address);
        let saved = |k: &_| self.servers.iter().find(|s| s.key == *k);
        first_choice(to.as_ref().and_then(|k| saved(k.as_str())))
    }

    /// Whether there is a sign-in to keep at the saved server `key`: one that
    /// is kept, or one that runs now.
    pub fn can_auto_connect(&self, key: &str, cx: &App) -> bool {
        self.servers
            .iter()
            .any(|s| s.key == key && s.remembered.is_some())
            || self.models.read(cx).signed_in_to(key, cx).is_some()
    }

    /// Turns Auto connect on or off for a saved server (row menu).
    pub fn set_server_auto_login(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        let set = self.backend.set_auto_login(key, on, cx);
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let now = set.await;
            this.update(cx, |v, cx| v.auto_login_set(&key, on, now, cx))
                .ok();
        })
        .detach();
    }

    fn auto_login_set(&mut self, key: &str, wanted: bool, now: bool, cx: &mut Context<Self>) {
        self.servers = self.backend.saved_servers();
        let server = self.servers.iter().find(|s| s.key == key).cloned();
        if let Some(server) = &server
            && wanted
            && !now
        {
            let name = streamer::server_name(server.shown_name(), key, cx);
            let text = Text::new(Key::SessionNotKept).arg("server", name);
            Toast::new(ToastKind::Warning, text).sticky().show(cx);
        }
        if self.selected.as_deref() == Some(key) {
            self.boxes.auto_login = now;
            self.check_store(cx);
        }
        cx.notify();
    }
}
