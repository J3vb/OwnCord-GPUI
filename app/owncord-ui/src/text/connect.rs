//! Sign-in, certificates, registration, recovery and ended sessions.

keys! {
    /// "Sign in" (title and button).
    SignInTitle = "Sign in";
    /// "Server address".
    HostLabel = "Server Address";
    /// "e.g. chat.example.com:8443".
    HostPlaceholder = "e.g. chat.example.com:8443";
    /// "Username".
    UsernameLabel = "Username";
    /// "Password".
    PasswordLabel = "Password";
    /// "Signing in…".
    SigningIn = "Signing in…";
    /// "Logging out…": `connect` waits for a sign-out of the same profile.
    SigningOut = "Logging out...";
    /// "Two-Factor Authentication".
    TotpTitle = "Two-Factor Authentication";
    /// The TOTP explanation; `{server}` asks for the code.
    TotpDescription = "Enter the 6-digit code for {server} from your authenticator app, or a recovery code.";
    /// Under the code field.
    TotpHint = "Signs in by itself after the sixth digit.";
    /// "Authentication or recovery code".
    TotpLabel = "Authentication or recovery code";
    /// "000000 or XXXXX-XXXXX".
    TotpPlaceholder = "000000 or XXXXX-XXXXX";
    /// "Verify".
    TotpVerify = "Verify";
    /// "Verifying…".
    TotpVerifying = "Verifying…";
    /// "Couldn't check the code. Try again.".
    TotpFailed = "Could not check the code. Try again.";
    /// "Cancel".
    Cancel = "Cancel";
    /// "Confirm the certificate fingerprint".
    CertFirstUseHeading = "Confirm the certificate fingerprint";
    /// First-use explanation.
    CertFirstUseDescription =
        "This is the first connection to this server, so its certificate is not yet trusted. Verify the fingerprint below out-of-band (e.g. with the server operator) before trusting it — on an untrusted network an attacker could present a fake certificate.";
    /// "Fingerprint".
    CertFingerprint = "Fingerprint";
    /// "Trust This Certificate".
    CertFirstUseAccept = "Trust This Certificate";
    /// "Certificate Changed".
    CertMismatchHeading = "Certificate Changed";
    /// The title over a first-use prompt.
    CertFirstUseTitle = "New Server Certificate";
    /// The title over a changed certificate.
    CertMismatchTitle = "Certificate Warning";
    /// Changed-certificate explanation.
    CertMismatchDescription =
        "This server is presenting a different certificate from the one you trusted before. Routine renewals from public certificate authorities no longer prompt, so seeing this on a server you use regularly deserves extra care: verify the fingerprint with the owner before accepting. Ask the server owner for the current fingerprint through another channel, such as a call or a chat outside OwnCord (the owner finds it on the admin Dashboard), and accept only if it matches Current below, character for character. If it does not match, or you cannot check, choose Disconnect.";
    /// "Previous".
    CertPrevious = "Previous";
    /// "Current".
    CertCurrent = "Current";
    /// "Accept New Certificate".
    CertMismatchAccept = "Accept New Certificate";
    /// "Disconnect".
    CertReject = "Disconnect";
    /// "Host".
    CertHost = "Host";
    /// "The certificate was not accepted, …".
    CertNotAccepted = "The certificate was not accepted, so the server stays disconnected.";
    /// "Incorrect username or password.".
    ErrorInvalidCredentials = "Incorrect username or password.";
    /// Nothing answers at the address.
    ErrorUnreachable = "Can't reach this server right now. It may be down or blocked on this network.";
    /// The server took too long.
    ErrorNoAnswer = "Couldn't reach this server — it may be offline. Check your connection and try again.";
    /// This computer has no network.
    ErrorOffline = "Your device reports no network connection. If your server is on a local network, try again.";
    /// A security filter in front of the server answers instead of it.
    FilterBlocks = "Your server's security filter is blocking the app. It wants a check the app can't show, like a captcha. This usually clears on its own. If it keeps happening, the server owner can allow OwnCord in the filter (see the hosting guide).";
    /// "The server had a problem. Try again in a moment.".
    ErrorServer = "The server could not complete that right now. Try again shortly.";
    /// The server answers that it cannot do this now.
    ErrorUnavailable = "The server is temporarily unavailable. Try again.";
    /// Something else than an OwnCord server answers.
    ErrorNotOwnCord = "The server answered with a web page instead of the API. A proxy or network gateway in front of it may be intercepting requests.";
    /// The server's answer is not one this version knows.
    ErrorUnreadable = "The server sent a reply this version of OwnCord cannot read. Update OwnCord or ask the server owner to update the server.";
    /// "Couldn't start your session. Sign in again.".
    ErrorSessionFailed = "Could not start your session. Try signing in again.";
    /// The remembered password is gone or was refused.
    ErrorSavedPasswordGone = "The saved password no longer works. Type your password.";
    /// The system keyring did not answer.
    ErrorKeychain = "Your saved sign-in could not be read on this device. Sign in again.";
    /// A session to come back to is over and no password is saved.
    ErrorSignInAgain = "Your session expired — sign in again.";
    /// The form names a server that is open with another account.
    ErrorOpenAsAnother =
        "{server} is open as {user}. Log out there first to sign in with another account.";
    /// A saved server that speaks a newer protocol.
    ServerNeedsAppUpdate = "Client update needed";
    /// A saved server whose certificate is new or changed: picking it asks.
    ServerUntrusted = "Check its certificate";
    /// A saved server that speaks an older protocol.
    ServerNeedsServerUpdate = "Server update needed";
    /// "Signed out", the connection state of a session that ended for good.
    SignedOut = "Signed out";
    /// The page of a session that ended (UI-46): a ban; `{server}`.
    EndedBannedTitle = "You have been banned from {server}";
    /// What a ban did.
    EndedBannedBody = "The server closed your session. Your other servers are not affected.";
    /// Before the way to appeal a ban.
    EndedAppealLabel = "To appeal,";
    /// How to appeal a ban when the server named no contact.
    EndedAppealBody = "contact the person who runs this server.";
    /// The same sign-in is in use somewhere else.
    EndedElsewhereTitle = "Signed in elsewhere";
    /// Its explanation.
    EndedElsewhereBody = "This sign-in is in use in another window or app.";
    /// The server no longer accepts the sign-in.
    EndedSignedOutTitle = "You were signed out";
    /// Its explanation; `{server}`.
    EndedSignedOutBody = "Your session on {server} ended. Sign in again to go back.";
    /// The server needs a newer app.
    EndedAppTooOldTitle = "Update this app to connect";
    /// Its explanation; `{server}`.
    EndedAppTooOldBody = "{server} runs a newer version of OwnCord than this app. Update this app to connect.";
    /// The app needs a newer server.
    EndedServerTooOldTitle = "This server is too old";
    /// Its explanation; `{server}`.
    EndedServerTooOldBody =
        "{server} runs an older version of OwnCord than this app. Ask the server owner to update it.";
    /// Versions differ and the server did not say which is older.
    EndedIncompatibleTitle = "Different versions";
    /// Its explanation; `{server}`.
    EndedIncompatibleBody =
        "{server} runs a different version of OwnCord, so this app can't connect.";
    /// The first sign-in did not finish.
    EndedNoAnswerTitle = "The server did not answer";
    /// Its explanation; `{server}`.
    EndedNoAnswerBody = "{server} did not finish the sign-in in time.";
    /// The app's own connection stopped on an error.
    EndedFailedTitle = "The connection stopped";
    /// Its explanation; `{server}`.
    EndedFailedBody = "This app ran into a problem with {server}. Try again to go on.";
    /// Closes the server's tab; it stays saved.
    EndedCloseTab = "Close tab";
    /// Removes the server from this app.
    EndedRemoveServer = "Remove server";
    /// Takes the sign-in back from the other place.
    EndedUseHere = "Use here";
    /// Signs in again.
    EndedSignInAgain = "Sign in again";
    /// Tries the server again.
    EndedTryAgain = "Retry";
    /// "Too many requests. Try again later.".
    ErrorRateLimited = "Too many requests. Try again later.";
    /// What the user did was not sent: there is no connection.
    ErrorNotConnected = "Not connected. Try again when you're back online.";
    /// Refused: the server's wait for new members runs.
    ErrorNewMember = "New members wait a few minutes before they can do this.";
    /// Refused: a moderator's timeout runs.
    ErrorTimedOut = "You're timed out";
    /// Refused: too many mentions.
    ErrorMentions = "Too many mentions, wait a moment.";
    /// The server gave up on the request; nothing happened.
    ErrorTookTooLong = "The server took too long";
    /// The server address is empty.
    HostRequired = "Server address is required.";
    /// The server address does not parse.
    HostInvalid =
        "That is not a server address. Use a name or IP address with an optional port, like chat.example.com:8443.";
    /// The username is empty.
    UsernameRequired = "Username is required.";
    /// The password is empty.
    PasswordRequired = "Password is required.";
    /// "Need an account? Register".
    RegisterLink = "Need an account? Register";
    /// "Create an account".
    RegisterTitle = "Register";
    /// "Register".
    RegisterSubmit = "Register";
    /// "Registering…".
    Registering = "Registering…";
    /// "Invite code".
    InviteCodeLabel = "Invite Code";
    /// "Invite code is required for registration.".
    InviteRequired = "Invite code is required for registration.";
    /// The rules of a new username (`{min}`, `{max}`).
    UsernameHint =
        "{min}–{max} characters: letters, digits, _ . and -. Start with a letter or digit.";
    /// The username is too short or too long (`{min}`, `{max}`).
    UsernameLength = "Username must be {min}–{max} characters.";
    /// "Username is reserved.".
    UsernameReserved = "Username is reserved.";
    /// The username holds an invisible character.
    UsernameInvisible = "Username must not contain invisible characters.";
    /// The username starts with something else.
    UsernameStart = "Username must start with a letter or digit.";
    /// The username holds another character.
    UsernameChars = "Username may only contain letters, digits, '_', '.' and '-'.";
    /// A combining mark without a letter.
    UsernameMarkPlacement = "Username has a combining mark that does not follow a letter.";
    /// Too many combining marks (`{max}`).
    UsernameMarkStack = "Username must not stack more than {max} combining marks.";
    /// The new password is too short (`{min}`).
    PasswordTooShort = "Password must be at least {min} characters.";
    /// "At least {min} characters.".
    PasswordHint = "Password must be at least {min} characters.";
    /// "Registration closed" (the button).
    RegistrationClosed = "Registration closed";
    /// The server takes no registrations.
    RegistrationClosedNotice = "Registration is closed on this server.";
    /// An admin must approve a new account.
    RegistrationApprovalNotice =
        "Registration requires admin approval. You can register now, but an admin must approve your account before you can sign in.";
    /// The registration waits for an admin.
    RegistrationReceived =
        "Registration received. An admin has to approve your account before you can sign in.";
    /// How long the server keeps messages: for good.
    RetentionKept = "keeps messages until they are deleted";
    /// What the server does with old messages; `{window}` is one of the
    /// three.
    RetentionNotice =
        "By default this server {window}; attachments are removed with their messages.";
    /// The heading over it on the Account page.
    RetentionHeading = "Message retention";
    /// How long the server keeps messages: one day.
    RetentionDay = "deletes messages after 1 day";
    /// How long the server keeps messages (`{days}`).
    RetentionDays = "deletes messages after {days} days";
    /// The link to account recovery.
    RecoverLink = "Lost your password or 2FA device? Recover your account";
    /// "Account recovery".
    RecoverTitle = "Account Recovery";
    /// What a recovery does.
    RecoverDescription =
        "Sign back in without your password or two-factor device. This sets a new password and signs out every other device.";
    /// The kit secret or credential field.
    RecoverSecretLabel = "Recovery kit secret or a recovery credential from your server owner";
    /// Placeholder of the recovery secret field.
    RecoverSecretPlaceholder = "Secret or credential";
    /// "New password".
    RecoverPasswordLabel = "New password";
    /// "Recover account".
    RecoverSubmit = "Recover account";
    /// "Recovering…".
    Recovering = "Recovering…";
    /// The secret field is empty.
    RecoverSecretRequired = "Enter your recovery kit secret or recovery credential.";
    /// "Couldn't recover your account. Check what you typed and try again.".
    RecoverFailed = "Account recovery failed. Please try again.";
    /// "Server busy, retrying…".
    ServerBusyRetrying = "Server busy, retrying…";
    /// The server has no room for another sign-in now.
    ErrorAuthBusy = "The server is busy right now. Try again in a moment.";
    /// "Your account has been suspended.".
    ErrorBanned = "Your account has been suspended.";
    /// Where to appeal (`{contact}`).
    ErrorBannedAppeal = "To appeal, contact the server owner: {contact}";
    /// Too many failed sign-ins for this account.
    ErrorAccountLocked =
        "Your account is temporarily locked after too many failed sign-in attempts. Try again later.";
    /// Too many failed recoveries.
    ErrorRecoveryLocked =
        "Account recovery is temporarily locked after too many failed attempts. Try again later.";
    /// "Too many failed attempts. Try again later.".
    ErrorTooManyAttempts = "Too many failed attempts. Try again later.";
    /// Too many registrations wait for an admin.
    ErrorRegistrationQueueFull =
        "This server is not accepting new applications right now. Try again later.";
    /// Too many registrations from this network.
    ErrorRegistrationRateLimited =
        "Too many accounts have been created from this network. Try again later.";
    /// "Couldn't create your account. Try again.".
    ErrorRegistrationFailed = "Registration failed. Please try again.";
    /// The server takes no new members now.
    ErrorRegistrationPaused = "This server isn't taking new members right now. Try again later.";
    /// The account exists; signing in failed.
    ErrorRegisteredSignInFailed =
        "Your account was created, but signing in failed. Sign in to continue.";
    /// The recovery worked; signing in failed.
    ErrorRecoveredSignInFailed =
        "Your new password is set, but signing in failed. Sign in with the new password.";
    /// The answer to a registration was lost.
    ErrorRegisterUnconfirmed =
        "The server's answer did not arrive, so it is not sure that your account was created. Try signing in. If that fails, register again.";
    /// The answer to a recovery was lost.
    ErrorRecoverUnconfirmed =
        "The server's answer did not arrive, so it is not sure that your new password is set. Try signing in with it. If that fails, recover again.";
    /// The TOTP code has the wrong shape.
    TotpInvalidCode = "Enter a 6-digit code or an 11-character recovery code.";
    /// "Remember password" (UI-01 form).
    RememberPassword = "Remember password";
    /// "Auto connect" (UI-01 form).
    AutoConnect = "Auto connect";
    /// Under an empty password field when the saved one will be used.
    PasswordSaved = "Leave empty to use the saved password";
    /// "Back to sign in" (code step, UI-02).
    TotpBack = "Back to sign in";
    /// "Copy" (certificate fingerprint, UI-03).
    CertCopy = "Copy";
    /// "Copied".
    CertCopied = "Copied";
    /// The optional compare field's label.
    CertCompareLabel = "Fingerprint from the server owner (optional)";
    /// The compare field's placeholder.
    CertComparePlaceholder = "Paste it here to compare";
    /// The pasted fingerprint equals the shown one.
    CertCompareMatch = "Matches, character for character";
    /// The pasted fingerprint differs.
    CertCompareMismatch = "Does not match";
    /// The tick box a changed certificate needs before Accept.
    CertCheckedWithOwner = "I checked the new fingerprint with the server owner";
    /// The code step took too long, or had too many wrong codes.
    ErrorTotpExpired = "This sign-in took too long or had too many wrong codes. Sign in again.";
    /// Remember password is ticked and there is no keychain (UI-153).
    NoStoreTitle = "No password store on this PC.";
    /// What can be done about it, and what that means.
    NoStoreHint =
        "OwnCord can keep your sign-in in a locked file instead. Anyone who can open your files could then open it.";
    /// Its button that chooses the file.
    NoStoreFile = "Keep it in a file";
    /// Its button that clears Remember password.
    NoStoreForget = "Don't remember";
    /// The file could not be made.
    NoStoreFailed = "Couldn't make the file, so nothing is remembered.";
    /// Under the tick boxes once the file was chosen.
    StoredInFile = "Kept in a file on this PC: there is no password store.";
    /// Remember password was ticked and nothing could be saved.
    PasswordNotSaved = "Could not save credentials — auto-login won't work";
    /// Auto connect was ticked and the session could not be kept.
    SessionNotKept = "Could not save credentials — auto-login won't work";
    /// The system keychain did not open.
    NoKeychain =
        "Your system's password store is not available, so nothing about {server} is kept after you quit: sign-ins and drafts. If it is locked, unlock it and sign in again.";
    /// The unsent text of the last run does not open.
    UnsentSetAside =
        "Messages and drafts you had not sent on {server} couldn't be read, so they are not back. OwnCord put their file aside.";
    /// The unsent text of the last run could not be read this time.
    UnsentNotRead =
        "Messages and drafts you had not sent on {server} couldn't be read just now. They are still on this PC: restart OwnCord to get them back. Until then nothing you leave unsent is kept.";
    /// A log out left something behind on this PC.
    LogOutNotRemoved =
        "You are logged out of {server}, but some of what this PC saved for the account is still there. OwnCord tries to remove it again at the next start.";
    /// The server did not get the log out.
    LogOutNotTold =
        "You are logged out on this PC, but {server} did not get the message. The sign-in stays valid there until it expires.";
    /// Over the sign-in form.
    ConnectSubtitle = "Connect to your server";
    /// Signed in: the server sends its channels.
    ConnectedTitle = "Connected!";
    /// Under it, who signed in.
    ConnectedAs = "Logged in as {username}";
    /// The channels are on their way.
    ConnectedLoading = "Loading server data...";
    /// They are there; the server opens.
    ConnectedReady = "Ready!";
}
