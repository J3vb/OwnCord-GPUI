//! The user's own themes.

keys! {
    /// The heading of the list.
    OwnThemes = "Your themes";
    /// What an own theme is.
    OwnThemesDesc =
        "Your own colours in place of the theme above. A theme file changes colours only. Ctrl+Shift+Backspace turns your theme off.";
    /// The empty list.
    OwnThemesEmpty = "No themes of your own yet.";
    /// Adds a theme from a file.
    ThemeImport = "Import .css";
    /// Switches a theme on.
    ThemeUse = "Use";
    /// Switches it off.
    ThemeTurnOff = "Turn off";
    /// The theme on screen.
    ThemeInUse = "In use";
    /// Copies the theme's file as text.
    ThemeCopy = "Copy";
    /// After Copy.
    ThemeCopied = "Theme CSS copied";
    /// Saves the theme as a file.
    ThemeExport = "Export";
    /// The file was not written.
    ThemeExportFailed = "Could not save the theme file";
    /// Deletes a theme.
    ThemeDelete = "Delete";
    /// Asks first (`{name}`).
    ThemeDeleteTitle = "Delete {name}?";
    /// What deleting does.
    ThemeDeleteBody = "The theme is removed from this device. Export it first to keep a copy.";
    /// The name of an imported file without one.
    ThemeUntitled = "Untitled theme";
    /// After an import (`{name}`).
    ThemeImported = "Imported {name}";
    /// Save without a name.
    ThemeNoName = "Give the theme a name.";
    /// No more fit (`{limit}`).
    ThemesFull = "You can keep up to {limit} themes. Delete one first.";
    /// Deleted while it was edited or picked.
    ThemeGone = "This theme was deleted.";
    /// Too long a file (`{limit}`).
    ThemeTooBig = "The theme is too big. The limit is {limit} characters.";
    /// Not a readable text file.
    ThemeUnreadable = "Could not read that file.";
    /// A file without a colour of the app.
    ThemeNoColors = "That file has no theme colours in it.";
    /// The bar after switching a theme on (`{seconds}`).
    ThemeKeepAsk = "Keep this theme? Going back to the previous one in {seconds} s.";
    /// Keeps it.
    ThemeKeep = "Keep theme";
    /// Does not.
    ThemeGoBack = "Go back";
    /// The accent row while an own theme is on.
    ThemeOwnAccent = "Your own theme brings its own accent colour.";
    /// A shortcut.
    KeybindsThemeOff = "Turn your own theme off";
}
