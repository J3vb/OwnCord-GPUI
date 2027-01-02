//! What opens over the chat, and what Escape closes: the channel and the
//! member list of a narrow window first, then what is being written.

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, Styled as _, Window, div,
};
use owncord_ui::{Theme, theme::ThemeTokens};

use super::super::cached::CachedColumn;
use super::super::conversation::Conversation;
use super::swipe::Edge;
use super::{Fold, ServerShell};
use crate::actions::ToggleMembers;

/// A panel over the chat, from its top to its bottom.
pub(super) fn over(t: &ThemeTokens) -> Div {
    let gap = t.layout.frame_gap;
    div()
        .absolute()
        .occlude()
        .top(gap)
        .bottom(gap)
        .flex()
        .shadow_lg()
        .rounded(t.radius.panel)
}

impl ServerShell {
    /// The member and the channel list, where they are over the chat.
    pub(super) fn lists_over(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Option<AnyElement>; 2] {
        if Self::on_phone(window, cx) {
            return [None, None];
        }
        let t = *Theme::of(cx);
        let gap = t.layout.frame_gap;
        let members = self.list_off(Edge::Right, window, cx).map(|off| {
            over(&t)
                .debug_selector(|| "member-overlay".into())
                .right(gap - off)
                .on_scroll(cx.listener(Self::on_pan))
                .on_back_gesture(cx.listener(Self::on_back))
                .child(self.right_column(window, cx))
                .into_any_element()
        });
        let sidebar = self.list_off(Edge::Left, window, cx).map(|off| {
            let width = t.layout.sidebar_width;
            over(&t)
                .debug_selector(|| "sidebar-overlay".into())
                .left(gap - off)
                .on_scroll(cx.listener(Self::on_pan))
                .on_back_gesture(cx.listener(Self::on_back))
                .child(CachedColumn::column(&self.sidebar_pane, width))
                .into_any_element()
        });
        [members, sidebar]
    }

    pub(crate) fn toggle_members(
        &mut self,
        _: &ToggleMembers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popout(cx);
        if Self::fold(window, cx) != Fold::Wide {
            self.members_overlay = !self.members_overlay;
            self.sidebar_overlay = false;
            if self.members_overlay && Self::fold(window, cx) == Fold::Narrow {
                self.close_thread(cx);
            }
            cx.notify();
            return;
        }
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.toggle_members();
            cx.notify();
        });
        cx.notify();
    }

    /// The menu button of the narrow layout.
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_overlay = !self.sidebar_overlay;
        self.members_overlay = false;
        cx.notify();
    }

    /// Closes the channel and the member list where they are over the chat.
    /// Returns whether one was open.
    pub(in crate::views) fn close_lists(&mut self) -> bool {
        let sidebar = std::mem::take(&mut self.sidebar_overlay);
        std::mem::take(&mut self.members_overlay) || sidebar
    }

    /// Escape closes an open overlay panel; other keys pass.
    pub(in super::super) fn close_overlays(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key != "escape" || ev.keystroke.modifiers.modified() {
            return;
        }
        if std::mem::take(&mut self.escape_ends_composition) {
            // The input method's own Escape: it ended the composition only.
            cx.stop_propagation();
            return;
        }
        let sidebar = self.sidebar_overlay || Self::fold(window, cx) != Fold::Narrow;
        if self.switcher.open || self.search_window.is_some() {
            self.close_switcher(window, cx);
            self.close_search(window, cx);
            cx.stop_propagation();
        } else if self.close_skin_tones(window, cx)
            || self.close_reaction_picker(window, cx)
            || self.close_volume_menu(window, cx)
            || self.cancel_room_status(window, cx)
            || (self.voice_panel.update(cx, |p, cx| p.close_card(cx)) && sidebar)
            || self.close_popout(cx)
        {
            cx.stop_propagation();
        } else if self.members_overlay || self.sidebar_overlay || self.status_menu {
            self.members_overlay = false;
            self.sidebar_overlay = false;
            self.status_menu = false;
            cx.stop_propagation();
            cx.notify();
        } else if self.escape_writing(window, cx) || self.escape_recording(window, cx) {
            cx.stop_propagation();
        } else if self.dock.update(cx, |d, cx| d.escape(window, cx)) {
            // The DM popup closed.
            cx.stop_propagation();
        } else if self.editing.is_some() {
            self.cancel_edit(window, cx);
            cx.stop_propagation();
        } else if self.input.message_box.read(cx).replying().is_some() {
            self.input
                .message_box
                .update(cx, |b, cx| b.cancel_reply(cx));
            cx.stop_propagation();
        } else if self.close_thread_pins(cx) || self.close_thread(cx) {
            cx.stop_propagation();
        } else if let Some(open) = &self.open
            && open.pane.clone().update(cx, Conversation::escape)
        {
            // Nothing left to close: back to the newest message.
            cx.stop_propagation();
        } else if self.decline_age(cx) {
            cx.stop_propagation();
        }
    }
}
