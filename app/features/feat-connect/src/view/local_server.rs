//! The row that stands in the list while no server is saved: a server on
//! this computer (J3vb/OwnCord `Client/src/app/connectProfiles.ts`). It is
//! not saved, so it has no menu and nothing is remembered for it; a click
//! fills in its address.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::SavedServer;
use owncord_ui::kit::IconName;
use owncord_ui::{Key, Text, Theme, pressable};

use super::ConnectView;
use super::narrow::{Room, row};

/// The address a server has on its own computer.
const ADDRESS: &str = "localhost:8443";

/// The row's server.
pub(super) fn local_server() -> SavedServer {
    SavedServer {
        key: ADDRESS.to_owned(),
        address: ADDRESS.to_owned(),
        name: Text::new(Key::ServersLocal).resolve().to_string(),
        username: String::new(),
        last_connected: None,
        accounts: Vec::new(),
        remembered: None,
        session_only: false,
        auto_login: false,
        external_content: None,
        own_name: String::new(),
        icon: None,
        epoch: None,
    }
}

impl ConnectView {
    /// The servers the list shows: the saved ones, or the one on this
    /// computer.
    pub fn listed(&self) -> &[SavedServer] {
        if self.servers.is_empty() {
            std::slice::from_ref(&self.local)
        } else {
            &self.servers
        }
    }

    /// Whether `key` is that of the row on this computer, shown now.
    pub(super) fn is_local(&self, key: &str) -> bool {
        self.servers.is_empty() && key == self.local.key
    }

    /// A click on the row: the form gets its address and keeps the username
    /// typed there.
    pub(super) fn pick_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_code_step(window, cx);
        self.question.typing = false;
        self.host.set_value(ADDRESS, window, cx);
        // What was typed there was for another server.
        self.password.clear_password(window, cx);
        self.boxes_chosen = false;
        self.follow_server(None, cx);
        if self.username.value(cx).trim().is_empty() {
            self.username.focus(window, cx);
        } else {
            self.password.focus(window, cx);
        }
        self.selected = Some(ADDRESS.to_owned());
        cx.notify();
    }

    /// The list of a narrow window without a saved server: the row and Add
    /// Server under it.
    pub(super) fn local_list(&self, room: Room, cx: &Context<Self>) -> gpui::Div {
        let c = Theme::of(cx).colors;
        let server = self.reveal.part("server-local", div(), cx);
        let foot = div()
            .px(px(12.))
            .py(px(10.))
            .border_t_1()
            .border_color(c.border)
            .child(
                self.add_button(cx)
                    .leading_icon(IconName::Plus)
                    .full_width(),
            )
            .children(self.import_link(cx));
        div()
            .child(server.child(self.local_row(room, cx)))
            .child(self.reveal.part("add-server", foot, cx))
    }

    fn local_row(&self, room: Room, cx: &Context<Self>) -> AnyElement {
        let c = Theme::of(cx).colors;
        let picked = self.selected.as_deref() == Some(ADDRESS);
        let line = pressable(row(div().id("server-local")), cx)
            .debug_selector(|| format!("server-{ADDRESS}"))
            .cursor_pointer();
        let line = if picked {
            line.bg(c.bg_active)
        } else {
            line.hover(move |s| s.bg(c.bg_hover))
        };
        line.on_click(cx.listener(|v, _, window, cx| v.click_server(ADDRESS, window, cx)))
            .children(self.server_lines(&self.local, room, cx))
            .into_any_element()
    }
}
