//! The user's own themes.

keys! {
    /// The heading of the list.
    OwnThemes = "Your themes";
    /// What an own theme is.
    OwnThemesDesc =
        "Your own colours in place of the theme above. A theme file changes colours only. Ctrl+Shift+Backspace turns your theme off.";
    /// The empty list.
    OwnThemesEmpty = "No themes of your own yet.";
    /// Makes a theme.
    ThemeNew = "New theme";
    /// Changes one.
    ThemeEdit = "Edit";
    /// Its name.
    ThemeName = "Name";
    /// The built-in theme a new one starts from.
    ThemeStartFrom = "Start from";
    /// The heading over the colours.
    ThemeColors = "Theme colours";
    /// Behind the messages.
    ThemeColorChat = "Chat";
    /// Behind the channels and the members.
    ThemeColorSide = "Side columns";
    /// Around them.
    ThemeColorFrame = "Window frame";
    /// Behind text fields and the open channel.
    ThemeColorFields = "Fields and selection";
    /// The text.
    ThemeColorText = "Text";
    /// Times, notes and what is less important.
    ThemeColorQuiet = "Quiet text";
    /// Buttons and marks.
    ThemeColorAccent = "Accent";
    /// Links.
    ThemeColorLinks = "Links";
    /// An empty colour field: the one of the theme it started from.
    ThemeColorOfBase = "As it was";
    /// The heading over the picture.
    ThemePicture = "Background picture";
    /// What it is.
    ThemePictureDesc =
        "Shown behind the chat. The picture is copied into the app, so it keeps working if you delete the file. Export and Copy only carry the colours.";
    /// Takes one.
    ThemePictureChoose = "Choose picture";
    /// Takes another.
    ThemePictureChange = "Change picture";
    /// Takes it away.
    ThemePictureRemove = "Remove picture";
    /// While it is copied.
    ThemePictureWorking = "Preparing the picture…";
    /// How much of the chat colour lies over it.
    ThemePictureDim = "Dim";
    /// How soft it is.
    ThemePictureBlur = "Blur";
    /// Another kind of file.
    ThemePictureKind = "Pick a PNG, JPEG or WebP picture.";
    /// Too large (`{limit}`).
    ThemePictureTooBig = "That picture is too big. The limit is {limit} MB.";
    /// Not read or not copied.
    ThemePictureUnreadable = "That picture can't be read. Pick another one.";
    /// Leaving the editor with changes.
    ThemeUnsavedBody = "Your theme has changes that are not saved yet.";
    /// The sample's server.
    ThemeSampleServer = "Friends";
    /// Its open channel.
    ThemeSampleChannel = "# general";
    /// Another one.
    ThemeSampleGames = "# games";
    /// Another one.
    ThemeSamplePhotos = "# photos";
    /// Its second message, before the link.
    ThemeSampleReply = "Yes! See";
    /// That link.
    ThemeSampleLink = "games.example";
    /// Its message box.
    ThemeSampleBox = "Message #general";
    /// Its button.
    ThemeSampleButton = "Join";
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
    ThemeExportFailed =
        "Couldn't save the theme file. Try another folder, or free up disk space.";
    /// Deletes a theme.
    ThemeDelete = "Delete";
    /// Asks first (`{name}`).
    ThemeDeleteTitle = "Delete {name}?";
    /// What deleting does.
    ThemeDeleteBody = "The theme is removed from this PC. Export it first to keep a copy.";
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
    ThemeUnreadable = "That file can't be read. Pick another one.";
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
