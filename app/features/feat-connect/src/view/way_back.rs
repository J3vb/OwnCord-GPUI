//! The button over the server list that leads back to a server that is signed
//! in to (UI-47).

use gpui::{App, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div};
use owncord_client::types::SessionId;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, streamer};

use super::ConnectView;

impl ConnectView {
    /// The server the user came from: the active one of those signed in to.
    fn way_back(&self, cx: &App) -> Option<(SessionId, SharedString)> {
        let entry = self.models.read(cx).servers.read(cx).active()?;
        let name = streamer::server_name(&entry.name, &entry.key, cx);
        Some((entry.session?, name))
    }

    /// The button. While servers of the launch are under way its place is
    /// kept free, so that no row moves under the pointer when one is there.
    pub(super) fn way_back_button(&self, cx: &App) -> Option<gpui::Div> {
        let back = self.way_back(cx);
        let list = self.models.read(cx).servers.read(cx);
        if back.is_some() || self.servers.iter().any(|s| list.is_launching(&s.key)) {
            self.way_back_kept.set(true);
        }
        if !self.way_back_kept.get() {
            return None;
        }
        let t = Theme::of(cx);
        let place = div().px(t.space.s4).pt(t.space.s4);
        let button = |name: SharedString| {
            let label = Text::new(Key::BackToServer).arg("server", name);
            Button::new("back-to-server", ButtonKind::Secondary, label).full_width()
        };
        let Some((session, name)) = back else {
            let empty = button(SharedString::default()).disabled(true);
            return Some(place.invisible().child(empty));
        };
        let navigator = self.models.read(cx).navigator.clone();
        let button = button(name).on_click(move |_, cx| {
            navigator.update(cx, |n, cx| {
                if n.open_server(session) {
                    cx.notify();
                }
            });
        });
        Some(
            place
                .debug_selector(|| "back-to-server".into())
                .child(button),
        )
    }
}
