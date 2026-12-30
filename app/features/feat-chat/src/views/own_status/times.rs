//! The times a status can be set for, folded open under it.

use gpui::{
    ClickEvent, Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::UserStatus;
use owncord_ui::{Text, Theme};

use super::TIMES;
use crate::views::shell::ServerShell;

/// How long `status` can be set for.
pub(super) fn status_times(status: UserStatus, cx: &mut Context<ServerShell>) -> Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    div().children(TIMES.map(|(id, key, ms)| {
        owncord_ui::pressable(div().id(SharedString::from(format!("status-for-{id}"))), cx)
            .debug_selector(move || format!("status-for-{id}"))
            .ml(px(20.))
            .px(px(10.))
            .py(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .text_color(c.text_normal)
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.pick_status(status, ms, cx);
            }))
            .child(Text::new(key).resolve())
    }))
}
