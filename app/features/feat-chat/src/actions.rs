//! The shell's keyboard actions (section 10.7). Key ids follow the current
//! client's catalog (J3vb/OwnCord `Client/src/lib/prefs/keybindCatalog.ts`).
//! None works under a dialog. Every one has its row in the table of
//! shortcuts (`feat_settings::keybinds`).

use gpui::{App, KeyBinding, actions};
use owncord_ui::overlay::OVERLAY_CONTEXT;

actions!(
    chat,
    [
        /// Opens the next text channel.
        NextChannel,
        /// Opens the previous text channel.
        PreviousChannel,
        /// Opens the next text channel with something to read.
        NextUnread,
        /// Opens the previous text channel with something to read.
        PreviousUnread,
        /// Marks every channel of the server read.
        MarkServerRead,
        /// Opens the emoji picker of the message box, or closes it.
        OpenEmoji,
        /// Chooses files for the message box.
        AttachFiles,
        /// Shows or hides the member list.
        ToggleMembers,
        /// Focuses the search field for jumping (UI-09).
        FocusSearch,
        /// Focuses the search field for message search (UI-09).
        FocusMessageSearch,
        /// Opens the GIFs over the message box in use, or closes them.
        OpenGifs,
    ]
);

pub use owncord_ui::chrome::SHELL_CONTEXT;

/// Registers the shell's key bindings.
pub fn bind_keys(cx: &mut App) {
    let screen = format!("{SHELL_CONTEXT} && !{OVERLAY_CONTEXT}");
    let screen = Some(screen.as_str());
    // A text field adds a caret on these keys (G-840).
    let field = format!("({SHELL_CONTEXT} > Input) && !{OVERLAY_CONTEXT}");
    let field = Some(field.as_str());
    cx.bind_keys([
        KeyBinding::new("alt-down", NextChannel, screen),
        KeyBinding::new("alt-up", PreviousChannel, screen),
        KeyBinding::new("alt-shift-down", NextUnread, screen),
        KeyBinding::new("alt-shift-up", PreviousUnread, screen),
        KeyBinding::new("alt-shift-down", NextUnread, field),
        KeyBinding::new("alt-shift-up", PreviousUnread, field),
        KeyBinding::new("shift-escape", MarkServerRead, screen),
        KeyBinding::new("ctrl-e", OpenEmoji, screen),
        KeyBinding::new("ctrl-shift-u", AttachFiles, screen),
        KeyBinding::new("ctrl-k", FocusSearch, screen),
        KeyBinding::new("ctrl-f", FocusMessageSearch, screen),
        KeyBinding::new("ctrl-g", OpenGifs, screen),
    ]);
}
