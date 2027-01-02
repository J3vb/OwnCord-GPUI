//! What floats over the shell (menus, pickers, the status menu, the volume
//! menu and the connection card) closes when a key or something else opens a
//! window, a list or another channel: it would stay on top of that.

use gpui::{App, Context, FocusHandle, Subscription, Window};

use super::shell::ServerShell;

/// Closes what floats when the keyboard leaves the shell for something shown
/// over it: the settings, or the list of shortcuts. A dialog sees to what it
/// was opened from itself.
pub(super) fn watch(
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> Subscription {
    cx.on_focus_out(focus, window, |_, _, window, cx| {
        // Not when the user goes to another program for a moment.
        let elsewhere = window.focused(cx).filter(|f| f.is_rendered(window));
        if elsewhere.is_some() {
            // This runs in a draw, where a notify is lost.
            cx.defer_in(window, ServerShell::close_floating);
        }
    })
}

impl ServerShell {
    /// Closes everything that floats over the shell. The focus stays where it
    /// is, unless it was in something that closed.
    pub(super) fn close_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = window
            .focused(cx)
            .filter(|_| !self.focus_floats(window, cx));
        owncord_ui::kit::close_menus(window, cx);
        self.close_skin_tones(window, cx);
        self.close_reaction_picker(window, cx);
        self.close_volume_menu(window, cx);
        if self.status_menu {
            self.shut_status_menu(cx);
        }
        self.voice_panel.update(cx, |p, cx| p.close_card(cx));
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }

    /// Closes what floats before a shortcut does its work: the keyboard
    /// leaves it for the message box first.
    pub(super) fn leave_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_floats(window, cx) {
            self.input.composer.focus(window, cx);
        }
        self.close_floating(window, cx);
    }

    /// Whether the keyboard is in something that floats.
    fn focus_floats(&self, window: &Window, cx: &App) -> bool {
        owncord_ui::kit::menu_focused(window, cx)
            || (self.reaction_picker.as_ref()).is_some_and(|p| p.has_focus(window, cx))
            || (self.volume_menu.as_ref()).is_some_and(|m| m.read(cx).has_focus(window, cx))
    }
}
