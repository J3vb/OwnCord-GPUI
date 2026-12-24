//! What opens over the chat, and what Escape closes: the channel and the
//! member list of a narrow window first, then what is being written.

use gpui::{Context, KeyDownEvent, Window};

use super::super::conversation::Conversation;
use super::{Fold, ServerShell};
use crate::actions::ToggleMembers;

impl ServerShell {
    pub(crate) fn toggle_members(
        &mut self,
        _: &ToggleMembers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popout(cx);
        // With the results open the toggle shows the member list instead,
        // also one that was hidden before the search.
        if self.search_panel.is_some() {
            self.replace_search_panel(window, cx);
            if Self::fold(window) != Fold::Wide {
                self.members_overlay = true;
                self.sidebar_overlay = false;
            } else {
                let navigator = self.models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.show_members(true) {
                        cx.notify();
                    }
                });
            }
            cx.notify();
            return;
        }
        if Self::fold(window) != Fold::Wide {
            self.members_overlay = !self.members_overlay;
            self.sidebar_overlay = false;
            if self.members_overlay && Self::fold(window) == Fold::Narrow {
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
    pub(super) fn close_lists(&mut self) -> bool {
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
        let search_overlay = self.search_panel.is_some() && Self::fold(window) != Fold::Wide;
        let sidebar = self.sidebar_overlay || Self::fold(window) != Fold::Narrow;
        if self.close_skin_tones(window, cx)
            || self.close_reaction_picker(window, cx)
            || self.close_volume_menu(window, cx)
            || self.cancel_room_status(window, cx)
            || (self.voice_panel.update(cx, |p, cx| p.close_card(cx)) && sidebar)
            || self.close_popout(cx)
        {
            cx.stop_propagation();
        } else if self.members_overlay || self.sidebar_overlay || self.status_menu || search_overlay
        {
            if search_overlay {
                self.close_search_panel(window, cx);
            }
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
        } else if self.message_box.read(cx).replying().is_some() {
            self.message_box.update(cx, |b, cx| b.cancel_reply(cx));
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
