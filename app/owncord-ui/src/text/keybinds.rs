//! Keybinds and voice keys.

keys! {
    /// The key that accepts a call.
    KeybindsAcceptCall = "Accept incoming call";
    /// The key that declines a call.
    KeybindsDeclineCall = "Decline incoming call";
    /// When those keys work.
    KeybindsCallNote = "While a call rings and OwnCord is in front.";
    /// Keybinds group heading.
    KeybindsNavigation = "Navigation";
    /// Keybinds group heading.
    KeybindsMessages = "Messages";
    /// Keybinds row.
    KeybindsQuickSwitcher = "Quick switcher";
    /// Keybinds row.
    KeybindsSearchMessages = "Search messages";
    /// Keybinds row.
    KeybindsOpenSettings = "Open settings";
    /// Keybinds row, and the title of the list it opens.
    KeybindsShowShortcuts = "Keyboard shortcuts";
    /// Keybinds row.
    KeybindsNextUnread = "Previous / next unread channel";
    /// Keybinds row.
    KeybindsMarkChannelRead = "Mark channel as read";
    /// Keybinds row.
    KeybindsMarkServerRead = "Mark server as read";
    /// Keybinds row.
    KeybindsAttachFiles = "Upload file";
    /// Keybinds row.
    KeybindsEmoji = "Emoji picker";
    /// Keybinds row.
    KeybindsBold = "Bold";
    /// Keybinds row.
    KeybindsItalic = "Italic";
    /// Keybinds row.
    KeybindsUnderline = "Underline";
    /// Keybinds row.
    KeybindsScrollChat = "Scroll chat";
    /// Keybinds row.
    KeybindsPickMessage = "Pick a message";
    /// When the pick-a-message key works.
    KeybindsPickMessageNote = "In a message box.";
    /// Keybinds row.
    KeybindsNextChannel = "Previous / next channel";
    /// Keybinds row.
    KeybindsCloseOverlay = "Close overlay / cancel";
    /// Keybinds row.
    KeybindsEditLast = "Edit last message";
    /// The key that opens the GIFs.
    KeybindsGifPicker = "GIF picker";
    /// Keybinds row.
    KeybindsZoom = "Zoom in / out / reset";
    /// Keybinds: voice keys.
    VoiceKeyTalk = "Push to talk";
    /// Keybinds: voice keys.
    VoiceKeyNotSet = "Not set";
    /// Keybinds: voice keys.
    KeybindsCommunication = "Communication";
    /// Keybinds row.
    KeybindsShowShortcutsRow = "Show keyboard shortcuts";
    /// Keybinds row.
    KeybindsToggleMute = "Toggle mute";
    /// Keybinds row.
    KeybindsToggleDeafen = "Toggle deafen";
    /// Keybinds row.
    KeybindsToggleScreenShare = "Toggle screen share";
    /// Keybinds row.
    KeybindsDisconnect = "Disconnect from voice";
    /// Keybinds group heading.
    KeybindsVoiceInput = "Voice input";
    /// Keybinds group heading.
    KeybindsGlobal = "Global shortcuts";
    /// Under the call keys.
    KeybindsVoiceHint = "Mute and deafen work anywhere. Camera, screen share and disconnect apply while you are connected to a voice channel.";
    /// Under the call keys.
    KeybindsLayoutNote = "On some keyboard layouts these keys can share a physical key with mute or deafen, and mute and deafen then win.";
    /// Under the call keys, on a portal.
    KeybindsPortalPriority = "Your desktop's own shortcuts take priority over these keys.";
    /// Under the message keys.
    KeybindsFormatHint = "Formatting shortcuts wrap the selected text while the message box has focus. Typing anywhere else in the chat starts a message.";
    /// Puts every picked key back.
    KeybindsResetAll = "Reset all keybinds";
    /// Puts one picked key back.
    KeybindsResetOne = "Reset";
    /// While a key is being picked.
    KeybindsPressKey = "Press a supported key...";
    /// Why a key was not taken.
    KeybindsNeedsModifier = "Hold Ctrl or Alt with the key, or use a function key on its own.";
    /// Why a key was not taken.
    KeybindsReserved = "Your system or text editing keeps that combination.";
    /// Why a key was not taken.
    KeybindsFixed = "That combination is a fixed shortcut in OwnCord.";
    /// Why a key was not taken.
    KeybindsUsedByTalk = "That key is used by Push to talk.";
    /// Why a key was not taken.
    KeybindsUsedBy = "Already used by {action}.";
    /// Why a push-to-talk key was not taken.
    KeybindsTalkKeyInUse = "That key is already used by the {action} keybind.";
    /// Why a mute or deafen key was not taken.
    KeybindsGlobalConflict = "That combination is already used by another shortcut.";
    /// Over the mute and deafen keys.
    KeybindsGlobalHint = "Mute and deafen also work while OwnCord is unfocused — via the global shortcuts you set below (Ctrl + Shift + M / Ctrl + Shift + D by default), or the tray menu. On Linux (X11) the global keys use the key positions of a US layout.";
    /// Where no key works from other apps.
    KeybindsGlobalUnsupported = "Mute and deafen work while OwnCord is unfocused through the tray menu. This desktop has no global shortcut service (Linux on GNOME 47 or older, Sway or another wlroots desktop), so global mute/deafen shortcuts are not available.";
    /// Over the portal's buttons.
    KeybindsPortalHint = "Your desktop manages these shortcuts. They work while OwnCord is unfocused, but your desktop keeps the keys for OwnCord in every app, so choose keys you do not need elsewhere.";
    /// Opens the desktop's dialog.
    KeybindsPortalSetUp = "Set up global shortcuts";
    /// Opens the desktop's settings.
    KeybindsPortalChange = "Change in system settings";
    /// Where the desktop has no dialog to change them.
    KeybindsPortalWhere = "To change these keys, open your desktop's shortcut settings: GNOME Settings > Keyboard > Shortcuts, or KDE System Settings > Shortcuts.";
    /// The dialog was closed.
    KeybindsPortalCancelled = "Setup was cancelled. No global shortcuts were changed.";
    /// The desktop's dialog failed.
    KeybindsPortalFailed = "Your desktop could not set up global shortcuts. Try again.";
    /// The desktop refused the keys.
    KeybindsPortalRefused = "Your desktop refused global shortcuts for OwnCord. Restart OwnCord. If it keeps happening, check that xdg-desktop-portal is running.";
    /// The desktop holds the keys and names none.
    KeybindsPortalUnnamed = "OwnCord's shortcuts are registered, but your desktop does not say which keys run them. Assign keys in your desktop's settings. On Hyprland, add lines like these to hyprland.conf: bind = CTRL SHIFT, M, global, {app}:toggle-mute (also toggle-deafen for deafen, and push-to-talk for Push to talk).";
    /// Instead of a key the desktop does not name.
    KeybindsSetInDesktop = "Set in your desktop";
    /// Under the push-to-talk key.
    KeybindsTalkHint = "PTT works globally and does not hijack the key. Capture supports function keys, navigation keys, Ctrl, Shift, Alt, Caps Lock, the key left of 1, and Mouse 4/5.";
    /// Under the push-to-talk key, on a portal.
    KeybindsTalkPortalHint = "On Wayland your desktop reserves this key for OwnCord in every app. Pick a function key; you can choose another in the system dialog. Clear turns Push to talk off in OwnCord, but your desktop keeps the key until you change it in system settings.";
    /// Where push-to-talk cannot work.
    KeybindsTalkUnsupported = "Push to talk needs a global key service, which this desktop does not have (Linux on GNOME 47 or older, Sway or another wlroots desktop). The key can be captured but never gates your microphone; use the mic button or tray instead.";
    /// Under push-to-talk while it is not the input mode.
    KeybindsTalkModeOff = "Push to talk is off, so this key does nothing. Turn it on in Voice & video under Input mode.";
    /// While a portal push-to-talk key is picked.
    KeybindsPressFunctionKey = "Press a function key (F1-F24)...";
    /// When the mouse rests on a key.
    KeybindsClickToSet = "Click to set keybind";
    /// The same, where the desktop holds the key.
    KeybindsClickThenFunctionKey = "Click, then press a function key";
    /// While the desktop's dialog is open.
    KeybindsPortalWaiting = "Waiting for your desktop...";
    /// The push-to-talk slider.
    KeybindsReleaseDelay = "Push to talk release delay";
    /// Its value.
    KeybindsReleaseMs = "{ms} ms";
    /// Takes a key away.
    KeybindsRemoveKey = "Remove {action} keybind";
    /// Takes the push-to-talk key away.
    KeybindsClear = "Clear";
}
