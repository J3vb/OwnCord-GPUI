//! The channel list and the member list of a phone: over the whole height of
//! the screen, the bars too, with the chat dimmed behind them.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/pages/main-page/SidebarDrawer.ts`.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, black, div,
};
use owncord_ui::Theme;

use crate::views::cached::CachedColumn;
use crate::views::shell::{Edge, ServerShell};

/// How dark the chat is behind a list that is all the way in.
const DIM: f32 = 0.6;

impl ServerShell {
    /// The list that is over the chat of a phone, `None` while there is none.
    pub(in crate::views) fn drawer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !Self::on_phone(window, cx) {
            return None;
        }
        let (side, off) = [Edge::Left, Edge::Right]
            .into_iter()
            .find_map(|side| Some((side, self.list_off(side, window, cx)?)))?;
        let t = *Theme::of(cx);
        let kept = window.insets().effective();
        let list = self.list_width(side, window, cx);
        let (name, content) = match side {
            Edge::Left => (
                "sidebar-overlay",
                CachedColumn::column(&self.sidebar_pane, list).into_any_element(),
            ),
            Edge::Right => (
                "member-overlay",
                self.right_column(window, cx).into_any_element(),
            ),
        };
        let panel = div()
            .debug_selector(move || name.into())
            .absolute()
            .top_0()
            .bottom_0()
            .occlude()
            .flex()
            .pt(kept.top)
            .pb(kept.bottom)
            .bg(t.colors.bg_secondary)
            .border_color(t.colors.border)
            .on_scroll(cx.listener(Self::on_pan))
            .on_back_gesture(cx.listener(Self::on_back))
            .child(content);
        let panel = match side {
            Edge::Left => panel.left(-off).pl(kept.left).border_r_1(),
            Edge::Right => panel.right(-off).pr(kept.right).border_l_1(),
        };
        let shown = (1. - off / (list + t.layout.frame_gap)).clamp(0., 1.);
        let shade = div()
            .id("list-shade")
            .debug_selector(|| "list-shade".into())
            .absolute()
            .inset_0()
            .occlude()
            .bg(black().opacity(DIM * shown))
            .on_scroll(cx.listener(Self::on_pan))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.close_lists() {
                    cx.notify();
                }
            }));
        Some(
            div()
                .absolute()
                .top(-kept.top)
                .bottom(-kept.bottom)
                .left(-kept.left)
                .right(-kept.right)
                .overflow_hidden()
                .child(shade)
                .child(panel)
                .into_any_element(),
        )
    }
}
