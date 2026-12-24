//! The servers that are signed in to already, and what an ended session
//! leaves of one.

use gpui::{App, Context, SharedString};
use owncord_client::platform::server_key_of;
use owncord_client::types::SessionId;
use owncord_ui::{Key, Text, UserText, streamer};

use super::ConnectView;

impl ConnectView {
    /// Shows the server `key` when it is signed in to already.
    pub(super) fn show_open_server(&self, key: Option<&str>, cx: &mut Context<Self>) -> bool {
        let models = self.models.read(cx);
        let Some(session) = key.and_then(|k| models.session_of(k, cx)) else {
            return false;
        };
        let navigator = models.navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_server(session) {
                cx.notify();
            }
        });
        true
    }

    pub(super) fn show_opening(&mut self, cx: &mut Context<Self>) {
        if self.opening.is_some() && self.show_open_server(self.opening.as_deref(), cx) {
            self.opening = None;
        }
    }

    /// Why `username` cannot sign in to the server `key` now: it is open as
    /// someone else, and a server has one session.
    pub(super) fn open_as_another(
        &self,
        key: Option<&str>,
        username: &str,
        cx: &App,
    ) -> Option<SharedString> {
        let models = self.models.read(cx);
        let session = models.signed_in_to(key?, cx)?;
        let entry = models.servers.read(cx).entry(session)?;
        // The name it signed in with; the tab has the display name.
        let saved = self.backend.saved_servers();
        let saved = saved.iter().find(|s| key == Some(s.key.as_str()))?;
        let user = Some(saved.username.as_str()).filter(|u| !u.is_empty())?;
        let username = username.trim();
        if username.is_empty() || username.eq_ignore_ascii_case(user) {
            return None;
        }
        Some(
            Text::new(Key::ErrorOpenAsAnother)
                .arg("server", streamer::server_text(&entry.key, &entry.name, cx))
                .arg("user", UserText::new(user.to_owned()).0)
                .resolve(),
        )
    }

    /// The session of the server at `address` that ended for good: its tab
    /// keeps nobody from signing in there again.
    pub(super) fn ended_at(&self, address: &str, cx: &App) -> Option<SessionId> {
        let key = server_key_of(address)?;
        let models = self.models.read(cx);
        let session = models.session_of(key.as_str(), cx)?;
        models
            .signed_in_to(key.as_str(), cx)
            .is_none()
            .then_some(session)
    }

    /// Closes the tab an ended session left at `address`, for the account
    /// that signs in there now.
    pub(crate) fn make_room_at(&self, address: &str, cx: &mut Context<Self>) {
        if let Some(session) = self.ended_at(address, cx) {
            self.backend.close_ended(session, cx);
        }
    }

    /// Closes the dialog and shows the server at `address` when it is signed
    /// in to already: a server has one session.
    pub(crate) fn leaves_for_open_server(&mut self, address: &str, cx: &mut Context<Self>) -> bool {
        let key = server_key_of(address);
        if self.ended_at(address, cx).is_some()
            || !self.show_open_server(key.as_ref().map(|k| k.as_str()), cx)
        {
            return false;
        }
        self.dialog = None;
        self.close_prompts(cx);
        self.backend.abandon(cx);
        cx.notify();
        true
    }
}
