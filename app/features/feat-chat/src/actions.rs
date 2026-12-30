//! The shell's keyboard actions (section 10.7). Key ids follow the current
//! client's catalog (J3vb/OwnCord `Client/src/lib/prefs/keybindCatalog.ts`).
//! None works under a dialog. Every one has its row in the table of
//! shortcuts (`feat_settings::keybinds`).

use gpui::{Action as _, App, KeyBinding, actions};
use owncord_client::SettingsStore;
use owncord_client::keybinds::{KeyAction, KeyCombo, Keys};
use owncord_ui::overlay::OVERLAY_CONTEXT;
use owncord_ui::rebind::{self, binding};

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

/// Where the keys of the server's screen work.
fn screen() -> String {
    format!("{SHELL_CONTEXT} && !{OVERLAY_CONTEXT}")
}

/// The bindings of the keys the user picks here.
fn user_bindings(keys: &Keys, cx: &App) -> Vec<KeyBinding> {
    let screen = screen();
    let screen = Some(screen.as_str());
    let key = |action| keys.of(action).map(KeyCombo::keystroke);
    let bindings = [
        key(KeyAction::Search).and_then(|k| binding(&k, FocusMessageSearch, screen, cx)),
        key(KeyAction::Upload).and_then(|k| binding(&k, AttachFiles, screen, cx)),
        key(KeyAction::Emoji).and_then(|k| binding(&k, OpenEmoji, screen, cx)),
        key(KeyAction::Gif).and_then(|k| binding(&k, OpenGifs, screen, cx)),
    ];
    bindings.into_iter().flatten().collect()
}

/// Binds the keys the user picks as they are now.
pub fn rebind(keys: &Keys, cx: &mut App) {
    let names = [
        FocusMessageSearch.name(),
        AttachFiles.name(),
        OpenEmoji.name(),
        OpenGifs.name(),
    ];
    let bindings = user_bindings(keys, cx);
    rebind::rebind(&names, bindings, cx);
}

/// Registers the shell's key bindings.
pub fn bind_keys(cx: &mut App) {
    let screen = screen();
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
        KeyBinding::new("ctrl-k", FocusSearch, screen),
    ]);
    let picked = user_bindings(&Keys::load(&SettingsStore::new()), cx);
    cx.bind_keys(picked);
}
