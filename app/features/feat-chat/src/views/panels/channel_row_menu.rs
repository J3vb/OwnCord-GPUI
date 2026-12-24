//! The right-click menu of a channel's row in the sidebar.

use gpui::{AnyElement, App, Div, IntoElement as _, Stateful};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::context_menu;
use owncord_viewmodel::Right;

use crate::views::shell::ServerShell;

/// `el`, the row of channel `id`, with its menu where it offers anything.
pub(super) fn with_menu(
    shell: &ServerShell,
    session: Option<SessionId>,
    id: ChannelId,
    is_text: bool,
    el: Stateful<Div>,
    cx: &App,
) -> AnyElement {
    let m = shell.models.read(cx);
    // A voice row without a chat may have nothing to offer.
    let offers = |s| {
        is_text
            || m.sidebar_pins.read(cx).supported(s)
            || m.rights(s, cx).has(Right::MANAGE_CHANNELS)
            || m.voice_chat_on(s, id, cx)
            || !shell.menu_source(s).channel(id, cx).is_empty()
    };
    match session.filter(|s| offers(*s)) {
        Some(s) => {
            let menu = shell.menu_source(s);
            context_menu(el, move |cx| menu.channel(id, cx)).into_any_element()
        }
        None => el.into_any_element(),
    }
}
