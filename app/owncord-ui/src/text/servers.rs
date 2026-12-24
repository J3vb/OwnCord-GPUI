//! Saved servers, tabs, joining, import, saved-file warnings and start failures.

keys! {
    /// A saved server's member count: "{count} online" (UI-01).
    ServerOnline = "{count} online";
    /// A saved server's answer time: "{ms} ms".
    ServerLatency = "{ms} ms";
    /// A saved server that did not answer.
    ServerUnreachable = "Unreachable";
    /// A saved server that answered that something is failing.
    ServerDegraded = "Having problems";
    /// The marker on a saved server that signs in at launch, named like the
    /// tick box of the form ([`Key::AutoConnect`]).
    ServersAutoLogin = "Auto connect";
    /// Row menu: sign in to this server at launch.
    ServersAutoLoginOn = "Turn on Auto connect";
    /// Toast: a server of the launch waits for a code, a password or a
    /// certificate. Argument: server.
    LaunchNeedsUser = "{server} needs you to sign in again.";
    /// Row menu: stop signing in to this server at launch.
    ServersAutoLoginOff = "Turn off Auto connect";
    /// The title of the message about a start that failed.
    StartFailedTitle = "OwnCord failed to start";
    /// Where the log of a failed start is.
    StartFailedLog = "The log is in {path}";
    /// Another instance holds the lock and does not answer.
    StartBusy =
        "OwnCord is already running but does not answer. Wait a moment, or end it and start it again.";
    /// The main window did not open.
    StartNoWindow = "OwnCord could not open its window. Updating the graphics driver often helps.";
    /// Linux: there is no desktop to open a window on.
    StartNoDisplay = "OwnCord needs a desktop to run on. No display was found.";
    /// "Servers" (saved-server list heading, UI-01).
    ServersHeading = "Servers";
    /// The saved-server list is empty.
    ServersEmpty = "No saved servers yet — add one below.";
    /// The same where Add Server stands beside it.
    ServersNone = "No saved servers yet";
    /// The folded list: how many servers it has besides the one it names.
    ServersMore = "{count} more servers";
    /// The same, for one.
    ServersMoreOne = "1 more server";
    /// The folded list while no server is picked: how many it has.
    ServersSaved = "{count} saved";
    /// Folds the opened list again.
    ServersHide = "Hide";
    /// "Add Server".
    ServersAdd = "Add Server";
    /// Row menu and dialog title: change a saved server's name or address.
    ServersEdit = "Edit Server";
    /// The Edit Server dialog's button.
    ServersEditSave = "Save";
    /// Under the address while it names another server.
    ServersEditMoved =
        "This is another address, so you sign in there again. What was saved for the old one is removed.";
    /// The sign-in screen's button to the server shown before; `{server}`.
    BackToServer = "Back to {server}";
    /// The menu of a server's tab: where it stands among the tabs (UI-155).
    TabPlaceMenu = "Tab order and folders";
    /// Moves a tab one place to the left.
    TabMoveLeft = "Move left";
    /// Moves a tab one place to the right.
    TabMoveRight = "Move right";
    /// Puts a server and the one after it in a new folder.
    TabGroupNext = "Create folder with next server";
    /// Puts a server in the folder `{name}`.
    TabMoveToFolder = "Move to {name}";
    /// Takes a server out of its folder.
    TabRemoveFromFolder = "Remove from folder";
    /// A folder of servers without a name of its own.
    FolderUnnamed = "Folder";
    /// The folder's own menu, under its servers.
    FolderOptions = "Folder options";
    /// Gives a folder a name; also that dialog's title.
    FolderRename = "Rename folder";
    /// The rename dialog's field.
    FolderNameLabel = "Folder name";
    /// The rename dialog's button.
    FolderRenameSave = "Rename";
    /// Colours a folder.
    FolderColor = "Folder color";
    /// A folder's servers become tabs of their own.
    FolderUngroup = "Ungroup";
    /// The colours of a folder.
    FolderBlue = "Blurple";
    /// See [`Key::FolderBlue`].
    FolderGreen = "Green";
    /// See [`Key::FolderBlue`].
    FolderYellow = "Amber";
    /// See [`Key::FolderBlue`].
    FolderRed = "Red";
    /// See [`Key::FolderBlue`].
    FolderPink = "Pink";
    /// See [`Key::FolderBlue`].
    FolderGrey = "Grey";
    /// The + button after the server tabs (UI-47).
    AddMenu = "Add or join a server";
    /// Its row for a new server.
    AddMenuAdd = "Add a server";
    /// Its row for an invite, and that dialog's title.
    AddMenuJoin = "Join with an invite link";
    /// The join dialog's field.
    JoinLabel = "Paste an invite link or code";
    /// The join dialog's example.
    JoinPlaceholder = "owncord://invite/…";
    /// The join dialog's button.
    JoinContinue = "Continue";
    /// What was pasted is no invite.
    JoinInvalid = "That isn't a valid invite link.";
    /// A pasted invite whose server is not known.
    InviteJoin = "Join with an invite";
    /// A pasted invite: "Join {server}".
    InviteJoinServer = "Join {server}";
    /// A pasted invite for a server the user is signed in to.
    InviteAlreadyIn = "You're already in this server";
    /// A removed server left something behind on this PC.
    ServerNotCleared =
        "{server} was removed, but not everything saved for it could be removed or signed out.";
    /// A saved server's row: "{user} \u{b7} {when}".
    ServerLastUser = "{user} \u{b7} {when}";
    /// A saved server never connected to.
    ServerNever = "Never";
    /// Server menu (UI-48): opens Settings on Notifications.
    ServerNotifications = "Notification settings";
    /// Server menu: leaves muted channels out of the sidebar.
    ServerHideMuted = "Hide Muted Channels";
    /// Server menu: opens the admin panel in the browser.
    ServerSettings = "Server Settings";
    /// The button under the server's name that opens the audit log (UI-150).
    ServerAuditLog = "Audit Log";
    /// The button under the server's name that opens the Moderation Center.
    ServerModeration = "Moderation Center";
    /// The bar with a server's welcome message (D-489).
    WelcomeTo = "Welcome to {server}";
    /// Closes that bar.
    WelcomeClose = "Close this message";
    /// Server tab menu (UI-49).
    ServerMarkRead = "Mark as read";
    /// Server tab menu.
    ServerCopyAddress = "Copy server address";
    /// Server tab menu; asks first.
    ServerRemoveAsk = "Remove server…";
    /// The first-run import card's title (UI-34).
    ImportTitle = "Bring over your servers?";
    /// "We found the OwnCord app on this PC with {count} servers."
    ImportFound = "We found the OwnCord app on this PC with {count} servers.";
    /// The same with one server.
    ImportFoundOne = "We found the OwnCord app on this PC with 1 server.";
    /// "+{count} more" under the first five offered servers.
    ImportMore = "+{count} more";
    /// The line about pins coming along.
    ImportPinsCome = "Trusted certificates and voice keys come along.";
    /// The line about passwords.
    ImportNoPasswords = "Passwords are not copied: sign in once on each.";
    /// "Not now" on the import card.
    ImportNotNow = "Not now";
    /// "Import {count} servers".
    ImportButton = "Import {count} servers";
    /// The same for one server.
    ImportButtonOne = "Import 1 server";
    /// "{count} servers imported" (done state).
    ImportDoneImported = "{count} servers imported";
    /// The same for one server.
    ImportDoneImportedOne = "1 server imported";
    /// ", {count} already here" after the imported count.
    ImportDoneAlready = ", {count} already here";
    /// A row's "Imported" mark.
    ImportRowImported = "Imported";
    /// A row's "Already here" mark.
    ImportRowAlready = "Already here";
    /// A row that was not added.
    ImportRowSkipped = "Not added";
    /// The done state's note.
    ImportDoneNote = "Sign in once on each; passwords were not copied.";
    /// The done state's warning when pins did not come along.
    ImportDonePinsMissed =
        "Some trusted certificates or voice keys could not be copied. You will be asked to confirm those servers again.";
    /// The done state's line when settings came along.
    ImportDoneSettings = "Your theme and other settings came along too.";
    /// "Done" on the import card.
    ImportDone = "Done";
    /// The link under Add Server that brings the card back.
    ImportLink = "Import from the OwnCord app";
    /// Advanced section: the import.
    ImportHeading = "Import";
    /// What the import brings over.
    ImportDesc =
        "Bring over the saved servers, trusted certificates and settings of the OwnCord app on this PC.";
    /// Advanced: the button that opens the import card.
    ImportOpen = "Import\u{2026}";
    /// The row menu's tooltip.
    ServersMenu = "Server options";
    /// "Remove server" (row menu).
    ServersRemove = "Remove server";
    /// The remove confirmation's title.
    ServersRemoveTitle = "Remove saved server?";
    /// The remove confirmation; `{name}` is the server.
    ServersRemoveBody =
        "Remove {name} from this app? Your account on the server is not touched. You can add it again, but the saved sign-in is deleted.";
    /// The remove confirmation, for a server that is signed in to.
    ServersRemoveOpen = "You are signed in there now. Its tab closes.";
    /// "Remove".
    ServersRemoveConfirm = "Remove";
    /// The pins file did not load; sign-in is off (`{path}`).
    SavedPinsUnreadable =
        "Saved certificates could not be read from {path}. Sign-in is off, so a changed certificate cannot pass as a new server. Fix or remove that file, then restart OwnCord.";
    /// Toast: a saved file can't be written.
    SaveFailing =
        "OwnCord can't save your latest changes. Free up disk space or close programs that hold its files. It keeps trying.";
    /// Sign-in: a folder of saved files can't be used: `{path}`.
    SavedFolderUnusable =
        "OwnCord can't use its folder {path}, so nothing saved was loaded. Sign-in is off, so a changed certificate cannot pass as a new server. Free up disk space or fix the folder's permissions, then restart OwnCord.";
    /// The saved-server file did not load (`{path}`).
    SavedServersUnreadable =
        "Saved servers could not be read from {path}. The list starts empty and changes are not saved until the file is fixed or removed.";
    /// The voice peer pin file did not load; voice is off (`{path}`).
    SavedVoicePinsUnreadable =
        "Saved voice security keys could not be read from {path}. Voice calls are off this run. Fix that file, then restart OwnCord.";
    /// The settings file did not load; defaults this run (`{path}`).
    SavedSettingsUnreadable =
        "Settings could not be read from {path}. OwnCord uses its defaults this run and changes are not saved until the file is fixed or removed.";
    /// A saved file from a newer version (`{path}`).
    SavedFileNewer =
        "{path} was saved by a newer version of OwnCord. Changes are not saved this run.";
    /// "Server Name".
    ServersAddNameLabel = "Server Name";
    /// "My Server".
    ServersAddNamePlaceholder = "My Server";
    /// "Host Address".
    ServersAddHostLabel = "Host Address";
    /// The typed address does not parse.
    ServersAddInvalidHost = "Invalid server address (expected host or host:port)";
    /// The typed name of a server does not fit in the list.
    ServersAddLongName = "This name is too long. Use a shorter one.";
    /// The server being edited was removed in the meantime.
    ServersEditGone = "This server is no longer in your list.";
    /// The server is saved already.
    ServersAddDuplicate = "This server is already in your list.";
    /// The list holds the most servers it can.
    ServersAddFull = "The saved-server list is full. Remove a server first.";
    /// The tagline under the logo.
    BrandTagline = "Self-hosted chat \u{2014} Your server, your rules";
    /// The server-tab overflow button, "+{count}" (UI-08).
    TabsMore = "+{count}";
    /// On the tab of a server in the background without a connection.
    TabOffline = "Offline. Trying again by itself.";
    /// On the tab of a server in the background that signed the user out.
    TabSignedOut = "Signed out. Click to sign in again.";
    /// On the tab of a server in the background that shows another
    /// certificate than before.
    TabCertificate = "Its certificate needs your answer. Click to look.";
}
