//! What Escape does in the Direct dock.

use gpui::{App, Context, Window};

use super::DirectDock;

impl DirectDock {
    /// Escape: closes the "+N" menu, else the Direct panel. Returns whether
    /// it took the key.
    pub(crate) fn escape_panels(&mut self, cx: &mut Context<Self>) -> bool {
        if self.more_open {
            self.more_open = false;
            cx.notify();
            return true;
        }
        let open = self.models.read(cx).navigator.read(cx).direct_open();
        if open {
            self.toggle_direct(cx);
        }
        open
    }

    /// Whether the keyboard is in the popup.
    pub(crate) fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.popup.is_some() && self.popup_focus.contains_focused(window, cx)
    }

    /// Escape: closes a panel, else minimises the popup when focus is in it.
    /// Returns whether it took the key.
    pub(crate) fn escape(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.escape_panels(cx) {
            return true;
        }
        if self.holds_focus(window, cx) {
            self.minimise(cx);
            return true;
        }
        false
    }
}
