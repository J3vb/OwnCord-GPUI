//! The right-click menu of a channel's row in the sidebar.

use gpui::{AnyElement, App, Div, IntoElement as _, Stateful};
use owncord_client::types::ChannelId;
use owncord_ui::kit::context_menu;

use super::Plan;
use crate::views::shell::ServerShell;

/// `el`, the row of channel `id`, with its menu where it offers anything.
pub(super) fn with_menu(
    shell: &ServerShell,
    plan: &Plan,
    id: ChannelId,
    is_text: bool,
    el: Stateful<Div>,
    cx: &App,
) -> AnyElement {
    let m = shell.models.read(cx);
    // A voice row without a chat may have nothing to offer.
    let offers = |s| {
        is_text
            || plan.may_pin
            || plan.manages
            || m.voice_chat_on(s, id, cx)
            || !shell.menu_source(s).channel(id, cx).is_empty()
    };
    match plan.session.filter(|s| offers(*s)) {
        Some(s) => {
            let menu = shell.menu_source(s);
            context_menu(el, move |cx| menu.channel(id, cx)).into_any_element()
        }
        None => el.into_any_element(),
    }
}
