//! Which server a call is on (UI-11, UI-62): its icon and its name, once the
//! user is signed in to more than one.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use owncord_client::types::SessionId;
use owncord_ui::{Key, ServerIcon, Text, Theme, UserText, streamer};
use owncord_viewmodel::ViewModels;

/// The line under the caller or the channel of a call.
#[derive(Clone, PartialEq, Eq, IntoElement)]
pub(super) struct CallServer {
    key: SharedString,
    name: SharedString,
    /// The stronger look of the call's card.
    strong: bool,
}

impl CallServer {
    /// The server of `session`; nothing while it is the only one.
    pub(super) fn of(m: &ViewModels, session: SessionId, cx: &App) -> Option<Self> {
        let servers = m.servers.read(cx);
        let signed_in = servers.entries().iter().filter(|e| e.session.is_some());
        if signed_in.count() < 2 {
            return None;
        }
        let entry = servers.entry(session)?;
        Some(Self {
            key: SharedString::from(entry.key.to_string()),
            name: UserText::new(entry.name.to_string()).0,
            strong: false,
        })
    }

    pub(super) fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    /// `text` with the server's name, for a tooltip.
    pub(super) fn after(&self, text: SharedString, cx: &App) -> SharedString {
        let name = streamer::server_text(&self.key, &self.name, cx);
        Text::new(Key::CallOnServer)
            .arg("text", text)
            .arg("server", name)
            .resolve()
    }
}

impl RenderOnce for CallServer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let color: Hsla = if self.strong {
            t.colors.text_normal
        } else {
            t.colors.text_muted
        };
        div()
            .debug_selector(|| "call-server".into())
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(t.text.xs)
            .text_color(color)
            .when(self.strong, |d| {
                d.mt(px(4.)).font_weight(FontWeight::SEMIBOLD)
            })
            .child(ServerIcon::new(
                self.key.clone(),
                self.name.clone(),
                px(14.),
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(streamer::server_name(&self.key, self.name, cx)),
            )
    }
}
