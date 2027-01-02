//! The keyboard and the recording bar.

use gpui::{App, Context, FocusHandle, KeyDownEvent, Window};

use super::super::message_box::MessageBox;
use super::super::shell::ServerShell;
use super::VoiceBar;

impl MessageBox {
    /// Whether a voice message is in the place of the text.
    pub(in crate::views) fn is_recording(&self, cx: &App) -> bool {
        (self.tray()).is_some_and(|t| t.read(cx).is_recording(cx))
    }

    /// Gives the keyboard to the text, or to the voice message in its place.
    pub(in crate::views) fn focus_box(&self, window: &mut Window, cx: &mut App) {
        match self.tray() {
            Some(tray) => tray.update(cx, |t, cx| t.focus_box(window, cx)),
            None => self.composer.focus(window, cx),
        }
    }

    /// What [`Self::focus_box`] gives the keyboard to.
    pub(in crate::views) fn box_handle(&self, cx: &App) -> FocusHandle {
        match self.tray() {
            Some(tray) => tray.read(cx).box_handle(cx),
            None => self.composer.focus_handle(cx),
        }
    }
}

impl VoiceBar {
    /// What takes the keyboard instead of the box the bar is in place of.
    pub(in crate::views) fn keyboard(&self) -> Option<FocusHandle> {
        self.is_open().then(|| self.focus.clone())
    }

    /// Enter and Space send, unless a button has the focus itself. Escape is
    /// the shell's: it closes what lies over the bar first.
    pub(super) fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let send = matches!(ev.keystroke.key.as_str(), "enter" | "space");
        if send && !ev.keystroke.modifiers.modified() && self.focus.is_focused(window) {
            self.submit(window, cx);
            cx.stop_propagation();
        }
    }
}

impl ServerShell {
    /// Escape closes the "+N" menu or the Direct panel, else it drops the
    /// recording of the pane the keyboard is in: outside the thread and the
    /// DM popup that is the main one.
    pub(in crate::views) fn escape_recording(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dock.update(cx, |d, cx| d.escape_panels(cx)) {
            return true;
        }
        let (thread, dock) = (self.thread_panel.read(cx), self.dock.read(cx));
        let tray = if thread.holds_focus(window, cx) {
            thread.tray()
        } else if dock.holds_focus(window, cx) {
            dock.tray()
        } else {
            &self.input.tray
        };
        (tray.clone()).update(cx, |t, cx| t.discard_voice(window, cx))
    }
}
