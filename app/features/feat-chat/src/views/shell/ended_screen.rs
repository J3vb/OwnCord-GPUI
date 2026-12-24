//! The window while the session of the server shown has ended: its page under
//! the top bar, and the call on another server under that.

use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, Stateful, Styled as _, Window, div,
};
use owncord_ui::Theme;

use super::ServerShell;

impl ServerShell {
    pub(super) fn ended_screen(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let t = *Theme::of(cx);
        let call = crate::views::ended_call::bar(self, cx);
        let page = crate::views::ended::page(self, call.is_some(), cx)?;
        let screen = div()
            .id("server-shell")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.colors.bg_tertiary)
            .text_color(t.colors.text_normal)
            .child(crate::views::chrome::top_bar(self, window, cx))
            .child(page)
            .children(call)
            .child(self.overlay.clone());
        Some(screen)
    }
}
