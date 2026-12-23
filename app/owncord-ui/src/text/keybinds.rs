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
    KeybindsMarkChannelRead = "Mark the channel as read";
    /// When the key works.
    KeybindsMarkChannelReadNote = "When nothing is open that Esc closes.";
    /// Keybinds row.
    KeybindsMarkServerRead = "Mark the whole server as read";
    /// Keybinds row.
    KeybindsAttachFiles = "Attach files";
    /// Keybinds row.
    KeybindsEmoji = "Emoji picker";
    /// Keybinds row.
    KeybindsBold = "Bold";
    /// Keybinds row.
    KeybindsItalic = "Italic";
    /// Keybinds row.
    KeybindsUnderline = "Underline";
    /// Keybinds row.
    KeybindsScrollChat = "Scroll the messages";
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
    /// When the edit-last key works.
    KeybindsEditLastNote = "In an empty message box.";
    /// Keybinds row.
    KeybindsZoom = "Zoom in / out / reset";
    /// Keybinds: voice keys.
    VoiceKeysHeading = "Voice keys";
    /// Keybinds: voice keys.
    VoiceKeysEverywhere = "These also work while another app is in front. Press a key to test it.";
    /// Keybinds: voice keys.
    VoiceKeysPortal =
        "Your desktop manages these keys. They work while another app is in front too, but your desktop keeps them for OwnCord, so choose keys you do not need elsewhere. Press a key to test it.";
    /// Keybinds: voice keys.
    VoiceKeysHereOnly =
        "Mute and deafen work while OwnCord is in front. This desktop gives an app no keys while another one is in front, so push to talk cannot work here.";
    /// Keybinds: voice keys.
    VoiceKeysSetUp = "Set up global keys";
    /// Keybinds: voice keys.
    VoiceKeysSystem = "Change in system settings";
    /// Keybinds: voice keys.
    VoiceKeysWhere =
        "To change these keys, open the shortcut settings of your desktop: GNOME Settings > Keyboard > Shortcuts, or KDE System Settings > Shortcuts.";
    /// Keybinds: voice keys.
    VoiceKeysUnnamed =
        "Your desktop knows these keys but does not say which they are. Assign them in its own settings: push-to-talk, toggle-mute and toggle-deafen.";
    /// Keybinds: voice keys.
    VoiceKeysRefused =
        "Your desktop refused global keys for OwnCord. Restart OwnCord. If it keeps happening, check that xdg-desktop-portal is running.";
    /// Keybinds: voice keys.
    VoiceKeysCancelled = "Cancelled. No key was changed.";
    /// Keybinds: voice keys.
    VoiceKeysFailed = "Your desktop could not set up global keys. Try again.";
    /// Keybinds: voice keys.
    VoiceKeyTalk = "Push to talk";
    /// Keybinds: voice keys.
    VoiceKeyHeld = "Held now";
    /// Keybinds: voice keys.
    VoiceKeyNotPressed = "Not pressed";
    /// Keybinds: voice keys.
    VoiceKeyUnavailable = "Not possible here";
    /// Keybinds: voice keys.
    VoiceKeyNotSet = "Not set";
    /// Keybinds: voice keys.
    VoiceKeySetInDesktop = "Set in your desktop";
    /// Keybinds: voice keys.
    VoiceKeyChange = "Change";
    /// Keybinds: voice keys.
    VoiceKeyClear = "Clear";
    /// Keybinds: voice keys.
    VoiceKeyReset = "Reset";
    /// Keybinds: voice keys.
    VoiceKeySet = "Set";
    /// Keybinds: voice keys.
    VoiceKeyPress = "Press a key...";
    /// Keybinds: voice keys.
    VoiceKeyPressFunction = "Press F1 to F24...";
    /// Keybinds: voice keys.
    VoiceKeyAsking = "Waiting for your desktop...";
    /// Keybinds: voice keys.
    VoiceKeyTaken = "That combination is already used by another shortcut.";
    /// Keybinds: voice keys.
    VoiceKeyUsedBy = "That key is already used by {action}.";
    /// Keybinds: voice keys.
    VoiceKeyTalkOff =
        "Push to talk is off, so its key does nothing. Turn it on in Voice & video under Input mode.";
    /// Keybinds: voice keys.
    VoiceKeyRelease = "Keep talking after release";
    /// Keybinds: voice keys.
    VoiceKeyReleaseDesc = "So the end of your sentence is not cut off";
    /// Keybinds: voice keys.
    VoiceKeyMs = "{ms} ms";
    /// Keybinds: voice keys.
    VoiceKeyDisconnect = "Disconnect from voice";
    /// Keybinds: voice keys.
    VoiceKeyDisconnectDesc = "Ctrl + Shift with this key, while OwnCord is in front.";
    /// Keybinds: voice keys.
    KeybindsCommunication = "Communication";
}
