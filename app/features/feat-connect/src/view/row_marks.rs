//! What a saved server's row shows of how it is: its icon with the dot and
//! the line about it.

use gpui::{
    App, ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::{SavedServer, ServerHealth};
use owncord_ui::{Key, ServerIcon, Text, Theme};

use super::{ConnectView, SLOW_ANSWER};

impl ConnectView {
    /// How a saved server is: the colour of its dot, the line about it and
    /// the colour of that.
    pub(super) fn row_health(
        &self,
        server: &SavedServer,
        cx: &App,
    ) -> (Option<gpui::Hsla>, Option<SharedString>, gpui::Hsla) {
        let c = Theme::of(cx).colors;
        if (self.models.read(cx).servers.read(cx)).is_launching(&server.key) {
            let line = Text::new(Key::Connecting).resolve();
            return (None, Some(line), c.text_muted);
        }
        let (dot, color) = match self.health.get(&server.key) {
            Some(ServerHealth::Up { latency, .. }) if *latency < SLOW_ANSWER => {
                (Some(c.sign(c.green)), c.text_muted)
            }
            Some(
                ServerHealth::Up { .. }
                | ServerHealth::Degraded
                | ServerHealth::NeedsAppUpdate
                | ServerHealth::NeedsServerUpdate
                | ServerHealth::Untrusted,
            ) => (Some(c.sign(c.yellow)), c.text_warning),
            Some(ServerHealth::Unreachable) => (Some(c.sign(c.red)), c.text_danger),
            None => (None, c.text_muted),
        };
        (dot, self.health_line(&server.key), color)
    }

    /// The icon of a saved server with its dot.
    pub(super) fn row_icon(
        server: &SavedServer,
        size: gpui::Pixels,
        dot: Option<gpui::Hsla>,
        cx: &App,
    ) -> gpui::Div {
        let t = Theme::of(cx);
        div()
            .flex_none()
            .relative()
            .child(
                ServerIcon::new(server.key.clone(), server.shown_name().to_owned(), size)
                    .radius(t.radius.md),
            )
            .when_some(dot, |d, dot| {
                d.child(
                    div()
                        .absolute()
                        .right(px(-3.))
                        .bottom(px(-3.))
                        .size(px(12.))
                        .rounded_full()
                        .border_2()
                        .border_color(t.colors.bg_secondary)
                        .bg(dot),
                )
            })
    }
}
