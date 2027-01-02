//! Page Up and Page Down, and typing with nothing selected (D-278).

use gpui::{Context, Window};
use owncord_ui::Page;

use super::shell::ServerShell;

impl ServerShell {
    /// The keys no focused element took.
    pub(super) fn on_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_overlays(ev, window, cx);
        self.start_typing(ev, window, cx);
    }

    /// Whether the keyboard is on the shell itself, on a row of the channel
    /// list or on a video in the main pane, which take no text.
    pub(super) fn has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        let on_video = || {
            super::video::keyboard_is_at(window)
                && !self.thread_panel.read(cx).holds_focus(window, cx)
                && !self.dock.read(cx).holds_focus(window, cx)
        };
        self.focus.is_focused(window) || self.channel_rows.keys.is_focused(window) || on_video()
    }

    /// What had the keyboard is gone, such as a video that scrolled away: the
    /// pane it was in takes it, else the shell.
    pub(super) fn keep_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        let around = window.focus_lost_restore_target(cx);
        let panes = [
            &self.thread_panel.read(cx).focus,
            &self.dock.read(cx).popup_focus,
        ];
        let pane =
            around.and_then(|around| panes.into_iter().find(|p| p.contains(&around, window)));
        let to = pane.unwrap_or(&self.focus).clone();
        window.focus(&to, cx);
    }

    /// The rows the keyboard is on (tests).
    pub fn rows_with_keyboard(&self, window: &Window) -> Option<&'static str> {
        [
            ("channels", &self.channel_rows.keys),
            ("servers", &self.server_tabs),
            ("popout", &self.popout_rows.keys),
        ]
        .into_iter()
        .find_map(|(name, rows)| rows.is_focused(window).then_some(name))
        .or_else(|| self.member_rows.has_keyboard(window).then_some("members"))
    }

    /// Page Up and Page Down scroll the messages, also from the message
    /// box, whose own page keys have nothing to scroll. Not while an input
    /// method composes: it turns its list of words with them. Returns
    /// whether the key was used.
    pub(super) fn scroll_key(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let towards = match key {
            "pageup" => Page::Older,
            "pagedown" => Page::Newer,
            _ => return false,
        };
        let in_composer =
            self.input.composer.is_focused(window, cx) && !self.input.composer.is_composing(cx);
        // The thread scrolls the main list too, as the message box does; the
        // DM popup covers it, so it is left alone there.
        let on_main =
            self.has_keyboard(window, cx) || self.thread_panel.read(cx).is_focused(window, cx);
        if !(in_composer || on_main) || self.overlay.read(cx).depth() > 0 {
            return false;
        }
        let Some(open) = &self.open else {
            return false;
        };
        open.list
            .clone()
            .update(cx, |list, cx| list.scroll_page(towards, cx));
        true
    }

    /// A letter typed while no field has the focus goes to the message box of
    /// the pane last pressed, and so does what follows it.
    fn start_typing(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlay.read(cx).depth() > 0 {
            return;
        }
        let on_shell = self.has_keyboard(window, cx) || self.member_rows.has_keyboard(window);
        let main = on_shell && self.open.is_some() && !self.input.posting.locked();
        let message_box = if main {
            Some(self.input.message_box.clone())
        } else {
            (self.thread_panel.read(cx).typing_box(window, cx))
                .or_else(|| self.dock.read(cx).typing_box(window, cx))
        };
        let Some(message_box) = message_box else {
            return;
        };
        let text = match typed(ev) {
            Typed::No => return,
            Typed::Text(text) => Some(text),
            // The system adds the accent to the next letter.
            Typed::DeadKey => None,
        };
        message_box.update(cx, |b, cx| b.focus_box(window, cx));
        // A voice message is in the place of the text: it takes no letters.
        let b = message_box.read(cx);
        let composer = (!b.is_recording(cx)).then(|| b.composer.clone());
        if let Some((text, composer)) = text.zip(composer) {
            composer.insert(text, window, cx);
        }
        // Handled here: the platform would type the letter a second time.
        cx.stop_propagation();
    }
}

/// Whether the keyboard is on the pane of `focus` itself or on a video in it:
/// what is typed is for its message box.
pub(super) fn pane_has_keyboard(
    focus: &gpui::FocusHandle,
    window: &Window,
    cx: &gpui::App,
) -> bool {
    focus.is_focused(window)
        || (super::video::keyboard_is_at(window) && focus.contains_focused(window, cx))
}

/// What a key press means as text.
#[derive(Debug, PartialEq, Eq)]
enum Typed<'a> {
    /// Not text: a shortcut, a named key, the space bar, a held key.
    No,
    /// One character.
    Text(&'a str),
    /// An accent that waits for its letter.
    DeadKey,
}

fn typed(ev: &gpui::KeyDownEvent) -> Typed<'_> {
    let k = &ev.keystroke;
    let m = &k.modifiers;
    // AltGr arrives as Ctrl and Alt on Windows, which marks what it types.
    let alt_gr = m.control && m.alt && ev.prefer_character_input;
    if ev.is_held || m.platform || ((m.control || m.alt) && !alt_gr) {
        return Typed::No;
    }
    let Some(text) = k.key_char.as_deref() else {
        return Typed::No;
    };
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_whitespace() && !c.is_control() => {
            // Without modifiers only a dead key asks for the text route.
            if ev.prefer_character_input && !alt_gr {
                Typed::DeadKey
            } else {
                Typed::Text(text)
            }
        }
        _ => Typed::No,
    }
}

#[cfg(test)]
mod tests {
    use gpui::{KeyDownEvent, Keystroke, Modifiers};

    use super::{Typed, typed};

    fn press(char: &str, modifiers: Modifiers, text_route: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers,
                key: "a".into(),
                key_char: Some(char.into()),
            },
            is_held: false,
            prefer_character_input: text_route,
        }
    }

    #[test]
    fn letters_and_altgr_characters_are_text_and_shortcuts_are_not() {
        let none = Modifiers::default();
        let shift = Modifiers::shift();
        let ctrl = Modifiers::control();
        let ctrl_alt = Modifiers { alt: true, ..ctrl };
        assert_eq!(typed(&press("a", none, false)), Typed::Text("a"));
        assert_eq!(typed(&press("A", shift, false)), Typed::Text("A"));
        assert_eq!(typed(&press("é", none, false)), Typed::Text("é"));
        // AltGr on Windows, against a shortcut on the same keys.
        assert_eq!(typed(&press("@", ctrl_alt, true)), Typed::Text("@"));
        assert_eq!(typed(&press("a", ctrl_alt, false)), Typed::No);
        assert_eq!(typed(&press("a", ctrl, false)), Typed::No);
        assert_eq!(typed(&press("a", Modifiers::alt(), false)), Typed::No);
        assert_eq!(typed(&press("a", Modifiers::command(), false)), Typed::No);
        assert_eq!(typed(&press(" ", none, false)), Typed::No);
        assert_eq!(typed(&press("^", none, true)), Typed::DeadKey);
        let mut held = press("a", none, false);
        held.is_held = true;
        assert_eq!(typed(&held), Typed::No);
        let mut named = press("a", none, false);
        named.keystroke.key_char = None;
        assert_eq!(typed(&named), Typed::No);
    }
}
