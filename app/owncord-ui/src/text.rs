//! UI text (section 10.5): components take [`Text`] (a catalog key plus
//! arguments) for UI strings and [`UserText`] for user content, so a
//! literal UI string has nowhere to go.
//!
//! English strings ported from J3vb/OwnCord `Client/src/i18n/` (AGPL-3.0):
//! `connect.ts` (sign-in, TOTP, certificate prompts, errors), `messaging.ts`
//! (composer), `messageStatus.ts` (dates) and `shell.ts` (shell labels); the
//! tray words from `Client/src-tauri/src/text.rs`.
//! The step-1 catalog is this table; Fluent catalogs with generated keys
//! (D-21) replace it without changing the `Text` interface.

use gpui::SharedString;

/// A catalog key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    /// "Sign in" (title and button).
    SignInTitle,
    /// "Connect to your server".
    SignInSubtitle,
    /// "Server Address".
    HostLabel,
    /// "e.g. chat.example.com:8443".
    HostPlaceholder,
    /// "Username".
    UsernameLabel,
    /// "Password".
    PasswordLabel,
    /// "Signing in…".
    SigningIn,
    /// "Signing out…": `connect` waits for a sign-out of the same profile.
    SigningOut,
    /// "Two-Factor Authentication".
    TotpTitle,
    /// The TOTP explanation.
    TotpDescription,
    /// "Authentication or recovery code".
    TotpLabel,
    /// "000000 or XXXXX-XXXXX".
    TotpPlaceholder,
    /// "Verify".
    TotpVerify,
    /// "Verifying…".
    TotpVerifying,
    /// "Verification failed.".
    TotpFailed,
    /// "Cancel".
    Cancel,
    /// "New Server Certificate".
    CertFirstUseTitle,
    /// "Confirm the certificate fingerprint".
    CertFirstUseHeading,
    /// First-use explanation.
    CertFirstUseDescription,
    /// "Fingerprint".
    CertFingerprint,
    /// "Trust This Certificate".
    CertFirstUseAccept,
    /// "Certificate Changed".
    CertMismatchHeading,
    /// Changed-certificate explanation.
    CertMismatchDescription,
    /// "Previous".
    CertPrevious,
    /// "Current".
    CertCurrent,
    /// "Accept New Certificate".
    CertMismatchAccept,
    /// "Disconnect".
    CertReject,
    /// "Host".
    CertHost,
    /// "The certificate was not accepted, …".
    CertNotAccepted,
    /// "Incorrect username or password.".
    ErrorInvalidCredentials,
    /// "Server unreachable".
    ErrorUnreachable,
    /// "Server error".
    ErrorServer,
    /// "Could not start your session. Try signing in again.".
    ErrorSessionFailed,
    /// The remembered password is gone or was refused.
    ErrorSavedPasswordGone,
    /// The system keyring did not answer.
    ErrorKeychain,
    /// A session to come back to is over and no password is saved.
    ErrorSignInAgain,
    /// A saved server that speaks a newer protocol.
    ServerNeedsAppUpdate,
    /// A saved server that speaks an older protocol.
    ServerNeedsServerUpdate,
    /// "Signed out", the connection state of a session that ended for good.
    SignedOut,
    /// The page of a session that ended (UI-46): a ban; `{server}`.
    EndedBannedTitle,
    /// What a ban did.
    EndedBannedBody,
    /// Before the way to appeal a ban.
    EndedAppealLabel,
    /// How to appeal a ban when the server named no contact.
    EndedAppealBody,
    /// The same sign-in is in use somewhere else.
    EndedElsewhereTitle,
    /// Its explanation.
    EndedElsewhereBody,
    /// The server no longer accepts the sign-in.
    EndedSignedOutTitle,
    /// Its explanation; `{server}`.
    EndedSignedOutBody,
    /// The server needs a newer app.
    EndedAppTooOldTitle,
    /// Its explanation; `{server}`.
    EndedAppTooOldBody,
    /// The app needs a newer server.
    EndedServerTooOldTitle,
    /// Its explanation; `{server}`.
    EndedServerTooOldBody,
    /// Versions differ and the server did not say which is older.
    EndedIncompatibleTitle,
    /// Its explanation; `{server}`.
    EndedIncompatibleBody,
    /// The first sign-in did not finish.
    EndedNoAnswerTitle,
    /// Its explanation; `{server}`.
    EndedNoAnswerBody,
    /// Closes the server's tab; it stays saved.
    EndedCloseTab,
    /// Removes the server from this app.
    EndedRemoveServer,
    /// Takes the sign-in back from the other place.
    EndedUseHere,
    /// Signs in again.
    EndedSignInAgain,
    /// Tries the server again.
    EndedTryAgain,
    /// "Too many requests. Try again later.".
    ErrorRateLimited,
    /// "Message #{channel}".
    ComposerPlaceholder,
    /// "Today at {time}".
    DateToday,
    /// "Yesterday at {time}".
    DateYesterday,
    /// "Connection lost. Retrying in {seconds} s".
    OfflineRetryIn,
    /// "Connection lost. Reconnecting…".
    OfflineReconnecting,
    /// "The server is restarting. Retrying in {seconds} s".
    OfflineRestart,
    /// Offline banner, before an announced restart. Argument: seconds.
    RestartIn,
    /// Offline banner, at the end of the restart countdown.
    RestartNow,
    /// "The server is busy. Reconnecting soon".
    OfflineBusy,
    /// "This version of OwnCord cannot read ... Trying again in {seconds} s".
    OfflineUnreadable,
    /// "Retry now".
    OfflineRetryNow,
    /// "Message waits until you are back online" (the composer offline).
    ComposerOffline,
    /// "You can't send messages until {time}" (a timeout; the composer).
    PostTimedOut,
    /// "New members can post in {time}" (a countdown; the composer).
    PostNewMember,
    /// "Text chat is turned off in this voice channel".
    PostVoiceChatOff,
    /// "Only moderators can post in announcement channels".
    PostAnnouncementOnly,
    /// "You don't have permission to send messages here".
    PostNotAllowed,
    /// "Welcome to #{channel}" (an empty channel).
    ChannelWelcome,
    /// "This is the start of the channel. Say hi!".
    ChannelWelcomeHint,
    /// "Today" (a day divider).
    DayToday,
    /// "Yesterday" (a day divider).
    DayYesterday,
    /// "Voice" (voice channels without a category).
    VoiceCategory,
    /// The narrow layout's menu button for the channel list (UI-10).
    ChannelsMenu,
    /// The search field's placeholder (UI-09).
    SearchJumpPlaceholder,
    /// "Jump to" results heading.
    SearchJumpTo,
    /// No result matched.
    SearchNoResults,
    /// The search field's placeholder in message search mode (UI-09).
    SearchMessagesPlaceholder,
    /// The results panel's title (UI-32).
    SearchResultsTitle,
    /// Scope: every channel.
    SearchScopeServer,
    /// Scope: the current channel.
    SearchScopeChannel,
    /// Scope: the current direct message, "{name}".
    SearchScopeDm,
    /// Sort: newest first.
    SearchSortNewest,
    /// Sort: best match first.
    SearchSortBest,
    /// A filter chip's remove button (tooltip).
    SearchRemoveFilter,
    /// The count line for one hit.
    SearchCountOne,
    /// The count line.
    SearchCount,
    /// The count line while more pages exist.
    SearchCountMore,
    /// A channel group's header.
    SearchGroupHeader,
    /// The line of a hit in a thread.
    SearchInThread,
    /// Stands for the words of a hit from a blocked user.
    BlockedMessage,
    /// Loads the next page of hits.
    SearchLoadMore,
    /// Nothing matched.
    SearchNone,
    /// Under the no-results line.
    SearchNoneHint,
    /// The search could not be done.
    SearchFailed,
    /// Asks again after a failure.
    SearchRetry,
    /// The server's search limit was hit.
    SearchRateLimited,
    /// Best-match order shows one page only.
    SearchTooBroad,
    /// The server refused the query.
    SearchBadFilter,
    /// Under the list when a further page failed.
    SearchMoreFailed,
    /// Above the members a filter takes: "from: members".
    SuggestMembers,
    /// The same while a name is typed.
    SuggestMembersMatching,
    /// Above the channels `in:` takes.
    SuggestChannels,
    /// The same while a name is typed.
    SuggestChannelsMatching,
    /// Above the fixed values of `has:` and `pinned:`.
    SuggestValues,
    /// In place of values: how a date is typed.
    SuggestDate,
    /// Above the filter words.
    SuggestAddFilter,
    /// Beside `from:` and `mentions:`.
    SuggestHintMember,
    /// Beside `in:`.
    SuggestHintChannel,
    /// Beside `has:`.
    SuggestHintHas,
    /// Beside `before:`, `after:` and `during:`.
    SuggestHintDate,
    /// Beside `pinned:`.
    SuggestHintPinned,
    /// The key hint under the filter list.
    SuggestKeys,
    /// "Member List".
    MemberListToggle,
    /// "Direct".
    Direct,
    /// "Accept" on a call that rings.
    CallAccept,
    /// "Decline" on a call that rings.
    CallDecline,
    /// `seconds`: how long it still rings.
    CallIsCallingYou,
    /// In a group; `name` calls, `seconds` as above.
    CallGroupIsCalling,
    /// "Calling {name}…".
    CallCalling,
    /// "Calling…".
    CallCallingShort,
    /// "Ringing stops after 30 seconds".
    CallRingingHint,
    /// "{name} declined the call".
    CallDeclined,
    /// "{name} declined".
    CallDeclinedShort,
    /// "{name} didn't answer".
    CallNoAnswer,
    /// "No answer".
    CallNoAnswerShort,
    /// "{name} is offline".
    CallPeerOffline,
    /// The user's own ring never went out.
    CallNotRung,
    /// "You're still in the call, so {name} can join later".
    CallStillIn,
    /// "Ring again".
    CallRingAgain,
    /// "Not in call".
    CallNotIn,
    /// "{name} left the call".
    CallPeerLeft,
    /// "{name} is calling…".
    CallIsCalling,
    /// "Voice call".
    CallVoiceCall,
    /// "Accept call".
    CallAcceptLong,
    /// "Decline call".
    CallDeclineLong,
    /// "{name} is in a call".
    CallLiveOne,
    /// "{count} people are in a call".
    CallLiveMany,
    /// "Join to talk".
    CallJoinHint,
    /// "Joining leaves {channel}".
    CallSwitchHint,
    /// "Join call".
    CallJoin,
    /// "Switch to this call".
    CallSwitch,
    /// "{name} is speaking".
    CallSpeaking,
    /// "Leave call".
    CallLeave,
    /// "Collapse".
    CallFold,
    /// "Expand".
    CallUnfold,
    /// "You".
    CallYou,
    /// "Resize call".
    CallResize,
    /// The button that calls a DM.
    CallStart,
    /// That button while the user is in the call.
    CallRunning,
    /// The key that accepts a call.
    KeybindsAcceptCall,
    /// The key that declines a call.
    KeybindsDeclineCall,
    /// When those keys work.
    KeybindsCallNote,
    /// "Connected".
    Connected,
    /// "Connecting…".
    Connecting,
    /// "Reconnecting…".
    Reconnecting,
    /// "Offline".
    Offline,
    /// "Online".
    Online,
    /// The server address is empty.
    HostRequired,
    /// The server address does not parse.
    HostInvalid,
    /// The username is empty.
    UsernameRequired,
    /// The password is empty.
    PasswordRequired,
    /// "Need an account? Register".
    RegisterLink,
    /// "Create an account".
    RegisterTitle,
    /// "Register".
    RegisterSubmit,
    /// "Registering…".
    Registering,
    /// "Invite Code".
    InviteCodeLabel,
    /// "Invite code is required for registration.".
    InviteRequired,
    /// The rules of a new username (`{min}`, `{max}`).
    UsernameHint,
    /// The username is too short or too long (`{min}`, `{max}`).
    UsernameLength,
    /// "Username is reserved.".
    UsernameReserved,
    /// The username holds an invisible character.
    UsernameInvisible,
    /// The username starts with something else.
    UsernameStart,
    /// The username holds another character.
    UsernameChars,
    /// A combining mark without a letter.
    UsernameMarkPlacement,
    /// Too many combining marks (`{max}`).
    UsernameMarkStack,
    /// The new password is too short (`{min}`).
    PasswordTooShort,
    /// "At least {min} characters.".
    PasswordHint,
    /// "Registration closed" (the button).
    RegistrationClosed,
    /// The server takes no registrations.
    RegistrationClosedNotice,
    /// An admin must approve a new account.
    RegistrationApprovalNotice,
    /// The registration waits for an admin.
    RegistrationReceived,
    /// How long the server keeps messages: for good.
    RetentionKept,
    /// The heading over it on the Account page.
    RetentionHeading,
    /// How long the server keeps messages: one day.
    RetentionDay,
    /// How long the server keeps messages (`{days}`).
    RetentionDays,
    /// The link to account recovery.
    RecoverLink,
    /// "Account recovery".
    RecoverTitle,
    /// What a recovery does.
    RecoverDescription,
    /// The kit secret or credential field.
    RecoverSecretLabel,
    /// Placeholder of the recovery secret field.
    RecoverSecretPlaceholder,
    /// "New password".
    RecoverPasswordLabel,
    /// "Recover account".
    RecoverSubmit,
    /// "Recovering…".
    Recovering,
    /// The secret field is empty.
    RecoverSecretRequired,
    /// "Recovery failed.".
    RecoverFailed,
    /// "Server busy, retrying…".
    ServerBusyRetrying,
    /// The server has no room for another sign-in now.
    ErrorAuthBusy,
    /// "Your account has been suspended.".
    ErrorBanned,
    /// Where to appeal (`{contact}`).
    ErrorBannedAppeal,
    /// Too many failed sign-ins for this account.
    ErrorAccountLocked,
    /// Too many failed recoveries.
    ErrorRecoveryLocked,
    /// "Too many failed attempts. Try again later.".
    ErrorTooManyAttempts,
    /// Too many registrations wait for an admin.
    ErrorRegistrationQueueFull,
    /// Too many registrations from this network.
    ErrorRegistrationRateLimited,
    /// "Registration failed. Please try again.".
    ErrorRegistrationFailed,
    /// The server takes no new members now.
    ErrorRegistrationPaused,
    /// The account exists; signing in failed.
    ErrorRegisteredSignInFailed,
    /// The recovery worked; signing in failed.
    ErrorRecoveredSignInFailed,
    /// The answer to a registration was lost.
    ErrorRegisterUnconfirmed,
    /// The answer to a recovery was lost.
    ErrorRecoverUnconfirmed,
    /// The TOTP code has the wrong shape.
    TotpInvalidCode,
    /// The member list heading.
    MembersHeading,
    /// A role group's header: "{role} — {count}" (UI-13).
    MembersRoleGroup,
    /// "ONLINE — {count}".
    MembersOnlineGroup,
    /// "OFFLINE — {count}".
    MembersOfflineGroup,
    /// A count past 99: "99+".
    CountOver99,
    /// A saved server's member count: "{count} online" (UI-01).
    ServerOnline,
    /// A saved server's answer time: "{ms} ms".
    ServerLatency,
    /// A saved server that did not answer.
    ServerUnreachable,
    /// A saved server that answered that something is failing.
    ServerDegraded,
    /// "Remember password" (UI-01 form).
    RememberPassword,
    /// "Auto connect" (UI-01 form).
    AutoConnect,
    /// Under an empty password field when the saved one will be used.
    PasswordSaved,
    /// The marker on a saved server that signs in at launch.
    ServersAutoLogin,
    /// Row menu: sign in to this server at launch.
    ServersAutoLoginOn,
    /// Row menu: stop signing in to this server at launch.
    ServersAutoLoginOff,
    /// "Idle" (UI-14 status menu).
    StatusIdle,
    /// "Do Not Disturb".
    StatusDnd,
    /// "Invisible".
    StatusInvisible,
    /// Settings > Account: heading of the status section.
    StatusHeading,
    /// Row: the status others see.
    StatusShowMeAs,
    /// Note under it.
    StatusShowMeAsNote,
    /// The note under Do Not Disturb.
    StatusDndNote,
    /// The note under Invisible.
    StatusInvisibleNote,
    /// The custom status field's placeholder.
    StatusCustomPlaceholder,
    /// Clears the custom status.
    StatusClearCustom,
    /// Opens the status menu (the user bar's tooltip).
    StatusChange,
    /// "Copy User ID".
    CopyUserId,
    /// "Log out" (status menu, the confirm's title and button).
    LogOut,
    /// "Are you sure you want to log out of {server}?"
    LogOutBody,
    /// What a log out forgets on this PC.
    LogOutForgets,
    /// "Edit profile".
    EditProfile,
    /// "Profile".
    ProfileHeading,
    /// "Display name".
    ProfileDisplayName,
    /// "Shown instead of your username".
    ProfileDisplayNamePlaceholder,
    /// "About me".
    ProfileAbout,
    /// "A little about you".
    ProfileAboutPlaceholder,
    /// "Banner colour".
    ProfileBannerColour,
    /// "No colour".
    ProfileBannerNone,
    /// "Save profile".
    ProfileSave,
    /// "Saving...".
    ProfileSaving,
    /// "Profile saved.".
    ProfileSaved,
    /// "Failed to save profile.".
    ProfileSaveFailed,
    /// "You can't change your display name while you are timed out.".
    ProfileTimedOut,
    /// "Too many changes. Try again in a minute.".
    ProfileRateLimited,
    /// "The server did not accept this profile. Check the fields and try again.".
    ProfileRejected,
    /// "Your profile can't be saved until the connection is back.".
    ProfileUnavailable,
    /// "A display name can be at most 32 characters.".
    ProfileNameTooLong,
    /// "This display name has characters that aren't allowed.".
    ProfileNameBadChars,
    /// "About me can be at most 300 characters.".
    ProfileAboutTooLong,
    /// "{count} / {max}".
    ProfileCounter,
    /// "@{username}".
    ProfileHandle,
    /// "Leaving with unsaved changes asks first".
    ProfileLeaveHint,
    /// "Unsaved changes".
    UnsavedTitle,
    /// "Your profile has changes that are not saved yet.".
    UnsavedBody,
    /// "Keep editing".
    KeepEditing,
    /// "Discard".
    Discard,
    /// The member list with nobody in it.
    MembersEmpty,
    /// A member's game line: "Playing {game}".
    MemberPlaying,
    /// "Listening to {song}".
    MemberListening,
    /// "In a voice channel" (the speaker icon's tooltip).
    MemberInVoice,
    /// "MODERATION" (a person's menu in voice, UI-64).
    ModeratorHeading,
    /// "Server mute".
    ModeratorMute,
    /// "Server unmute".
    ModeratorUnmute,
    /// "Server deafen".
    ModeratorDeafen,
    /// "Server undeafen".
    ModeratorUndeafen,
    /// "Move to".
    ModeratorMoveTo,
    /// "Disconnect".
    ModeratorDisconnect,
    /// Why the lines are grey while the connection is won back.
    ModeratorReconnecting,
    /// Why the lines are grey without a connection.
    ModeratorNotConnected,
    /// The AFK channel's tooltip.
    RoomAfkHint,
    /// "Set a channel status" (voice channel without one, UI-65).
    RoomStatusSet,
    /// Its tooltip.
    RoomStatusSetTip,
    /// "{text} (set by {name})".
    RoomStatusBy,
    /// "Channel status" (the empty field).
    RoomStatusPlaceholder,
    /// What Enter and Escape do in the status field.
    RoomStatusHint,
    /// "{name} is typing...".
    TypingOne,
    /// "{first} and {second} are typing...".
    TypingTwo,
    /// "{first}, {second}, and {third} are typing...".
    TypingThree,
    /// "Several people are typing...".
    TypingMany,
    /// A typist whose name is not known yet.
    TypingSomeone,
    /// "Mute".
    Mute,
    /// "Deafen".
    Deafen,
    /// Appearance settings.
    AppearancePreview,
    /// Appearance settings.
    AppearanceSampleOne,
    /// Appearance settings.
    AppearanceSampleTwo,
    /// Appearance settings.
    AppearanceSampleThree,
    /// Appearance settings.
    AppearanceAccent,
    /// Appearance settings.
    AppearanceAccentDesc,
    /// Appearance settings.
    AppearanceAccentTheme,
    /// Appearance settings.
    AppearanceAccentHex,
    /// "Clear search".
    SettingsSearchClear,
    /// The colour field's button: "Mix a colour".
    ColorMix,
    /// "Hue".
    ColorHue,
    /// "Saturation".
    ColorSaturation,
    /// "Lightness".
    ColorLightness,
    /// Appearance settings.
    AppearanceTextSize,
    /// Appearance settings.
    AppearanceFontSize,
    /// Appearance settings.
    AppearanceZoom,
    /// Appearance settings.
    AppearanceZoomDesc,
    /// Appearance settings.
    AppearanceZoomReset,
    /// Appearance settings.
    AppearanceDensity,
    /// Appearance settings.
    AppearanceDensityDesc,
    /// Appearance settings.
    AppearanceTime,
    /// Appearance settings.
    AppearanceClock,
    /// Appearance settings.
    AppearanceClockDesc,
    /// Appearance settings.
    AppearanceClock12,
    /// Appearance settings.
    AppearanceClock24,
    /// Appearance settings.
    AppearanceDate,
    /// Appearance settings.
    AppearanceDateDesc,
    /// Appearance settings.
    AppearanceDateMdy,
    /// Appearance settings.
    AppearanceDateDmy,
    /// Appearance settings.
    AppearanceDateYmd,
    /// The clock or the date as the region writes it.
    AppearanceAuto,
    /// Appearance settings.
    AppearanceCosy,
    /// Appearance settings.
    AppearanceCompact,
    /// Appearance settings.
    AppearanceLog,
    /// Appearance settings.
    AccessTextSize,
    /// Appearance settings.
    AccessTextSizeDesc,
    /// Appearance settings.
    SettingPixels,
    /// Accessibility settings.
    AccessMotion,
    /// Accessibility settings.
    AccessReadability,
    /// Accessibility settings.
    AccessColours,
    /// Accessibility settings.
    AccessChat,
    /// Text & images settings.
    ImagesMedia,
    /// Text & images settings.
    ImagesLinkPreview,
    /// Text & images settings.
    ImagesLinkPreviewDesc,
    /// Text & images settings.
    ImagesEmbeds,
    /// Text & images settings.
    ImagesEmbedsDesc,
    /// Text & images settings.
    ImagesInline,
    /// Text & images settings.
    ImagesInlineDesc,
    /// Text & images settings.
    ImagesAnimate,
    /// Text & images settings.
    ImagesAnimateDesc,
    /// Text & images settings.
    ImagesReset,
    /// Text & images settings.
    ImagesResetDesc,
    /// Text & images settings.
    ImagesResetButton,
    /// Text & images settings.
    ImagesResetDone,
    /// Accessibility settings.
    AccessReduceMotion,
    /// Accessibility settings.
    AccessReduceMotionDesc,
    /// Accessibility settings.
    AccessSyncMotion,
    /// Accessibility settings.
    AccessSyncMotionAsking,
    /// Accessibility settings.
    AccessSyncMotionNotAsking,
    /// Accessibility settings.
    AccessSyncMotionOff,
    /// Accessibility settings.
    AccessHighContrast,
    /// Accessibility settings.
    AccessHighContrastDesc,
    /// Accessibility settings.
    AccessLargeFont,
    /// Accessibility settings.
    AccessLargeFontDesc,
    /// Accessibility settings.
    AccessUnderline,
    /// Accessibility settings.
    AccessUnderlineDesc,
    /// Accessibility settings.
    AccessSaturation,
    /// Accessibility settings.
    AccessSaturationDesc,
    /// Accessibility settings.
    AccessRoleColours,
    /// Accessibility settings.
    AccessRoleColoursDesc,
    /// Accessibility settings.
    SettingPercent,
    /// The push-to-talk key, as the desktop lists it.
    PushToTalk,
    /// "Settings".
    Settings,
    /// "User" (settings breadcrumb).
    SettingsCrumbUser,
    /// "App" (settings breadcrumb).
    SettingsCrumbApp,
    /// "User settings" (nav heading).
    SettingsUserHeading,
    /// "App settings" (nav heading).
    SettingsAppHeading,
    /// "Search settings".
    SettingsSearch,
    /// No tab matches the search.
    SettingsNoMatch,
    /// "Close settings".
    SettingsClose,
    /// "Version {version}".
    SettingsVersion,
    /// Settings tab.
    TabAccount,
    /// Settings tab.
    TabPrivacySafety,
    /// Settings tab.
    TabMyUploads,
    /// The heading over the user's files.
    UploadsHeading,
    /// What the page is for.
    UploadsIntro,
    /// How much the files take.
    UploadsUsed,
    /// How much the files take on a server without a limit.
    UploadsUsedNoLimit,
    /// Sorts the files by date.
    UploadsNewest,
    /// Sorts the files by size.
    UploadsLargest,
    /// The search field's placeholder.
    UploadsSearch,
    /// A page is on its way.
    UploadsLoading,
    /// A page did not come.
    UploadsLoadFailed,
    /// Asks for the page again.
    UploadsRetry,
    /// Asks for the next page.
    UploadsLoadMore,
    /// The user has no files.
    UploadsEmpty,
    /// The search found no files.
    UploadsNoMatch,
    /// The title of the message about a start that failed.
    StartFailedTitle,
    /// Where the log of a failed start is.
    StartFailedLog,
    /// Another instance holds the lock and does not answer.
    StartBusy,
    /// The main window did not open.
    StartNoWindow,
    /// Linux: there is no desktop to open a window on.
    StartNoDisplay,
    /// The connection test's heading.
    DiagTitle,
    /// What the test does.
    DiagIntro,
    /// The tick box for the microphone step.
    DiagMicrophone,
    /// Starts the test.
    DiagStart,
    /// Starts it again.
    DiagAgain,
    /// Stops it.
    DiagCancel,
    /// It runs.
    DiagTesting,
    /// The user stopped it.
    DiagCancelled,
    /// It ended before its last step.
    DiagUnfinished,
    /// The server changed while it ran.
    DiagServerChanged,
    /// No step failed.
    DiagAllWell,
    /// One step failed.
    DiagProblemOne,
    /// Several steps failed.
    DiagProblems,
    /// No step could be tested.
    DiagNothing,
    /// How many steps passed.
    DiagCountPassed,
    /// How many failed.
    DiagCountFailed,
    /// How many had nothing to test.
    DiagCountNotTested,
    /// One step in words.
    DiagStepLine,
    /// A step works.
    DiagPassed,
    /// A step runs.
    DiagRunning,
    /// A step does not work.
    DiagFailed,
    /// A step had nothing to test.
    DiagNotTested,
    /// Unfolds the test's limits.
    DiagLimits,
    /// The test's limits.
    DiagLimitsText,
    /// The first step.
    DiagStepServer,
    /// The second.
    DiagStepSignIn,
    /// The third.
    DiagStepMessages,
    /// The fourth.
    DiagStepMicrophone,
    /// The fifth.
    DiagStepVoice,
    /// The sixth.
    DiagStepMedia,
    /// A step works on it.
    DiagChecking,
    /// The last step waits for sound.
    DiagListening,
    /// The server answered.
    DiagServerReached,
    /// No server is open.
    DiagNoServer,
    /// The server was too late.
    DiagServerTimeout,
    /// The server could not be reached.
    DiagServerRefused,
    /// The sign-in works.
    DiagSignInAccepted,
    /// It does not.
    DiagSignInRefused,
    /// Nobody is signed in.
    DiagSignInFirst,
    /// The live connection answered.
    DiagMessagesAnswered,
    /// It did not.
    DiagMessagesSilent,
    /// The microphone works.
    DiagMicrophoneHeard,
    /// The default one works.
    DiagMicrophoneDefaultHeard,
    /// It sent nothing.
    DiagMicrophoneSilent,
    /// There is no microphone.
    DiagMicrophoneMissing,
    /// It did not open.
    DiagMicrophoneFailed,
    /// It took too long.
    DiagMicrophoneTimeout,
    /// A call uses it.
    DiagMicrophoneInCall,
    /// The user left it out.
    DiagMicrophoneSkipped,
    /// The call is connected.
    DiagVoiceConnected,
    /// It is not.
    DiagVoiceDisconnected,
    /// The user is in no call.
    DiagVoiceNoCall,
    /// Sound arrived.
    DiagMediaHeard,
    /// None arrived.
    DiagMediaQuiet,
    /// The call changed meanwhile.
    DiagMediaCallChanged,
    /// The user is in no call.
    DiagMediaNoCall,
    /// The call has to connect first.
    DiagMediaNoVoice,
    /// The heading over what to send when asking for help.
    HelpTitle,
    /// Copies a report about the app.
    HelpCopy,
    /// Shows the log files.
    HelpFolder,
    /// What the two buttons do.
    HelpNote,
    /// It could not be shown.
    HelpFolderFailed,
    /// Something was copied.
    HelpCopied,
    /// The event log's switch.
    EventLogLabel,
    /// What the event log holds.
    EventLogDesc,
    /// The heading over the folded parts.
    LogsTechnical,
    /// Unfolds the log's lines.
    LogsClient,
    /// How many lines.
    LogsEntries,
    /// One line.
    LogsEntriesOne,
    /// How many warnings.
    LogsWarnings,
    /// One warning.
    LogsWarningsOne,
    /// How many errors.
    LogsErrors,
    /// One error.
    LogsErrorsOne,
    /// Which lines are listed.
    LogsShow,
    /// Every line.
    LogsAll,
    /// Details too.
    LogsDebug,
    /// What happens.
    LogsInfo,
    /// Warnings.
    LogsWarn,
    /// Errors.
    LogsError,
    /// The least serious level the log takes.
    LogsLevel,
    /// Copies the listed lines.
    LogsCopyAll,
    /// Empties the list.
    LogsClear,
    /// The list is empty.
    LogsEmpty,
    /// Unfolds the voice engine's state.
    LogsVoice,
    /// The file is in a direct message.
    UploadsInDm,
    /// The file is in a channel the user does not see.
    UploadsNoChannel,
    /// The file was never sent.
    UploadsPending,
    /// The file is the profile picture.
    UploadsAvatar,
    /// The file is the profile banner.
    UploadsBanner,
    /// The file is a group's icon.
    UploadsGroupIcon,
    /// The message with the file is deleted.
    UploadsDeleted,
    /// Removes the file.
    UploadsRemove,
    /// The file is being removed.
    UploadsRemoving,
    /// Title of the question before a file goes.
    UploadsRemoveTitle,
    /// What removing does.
    UploadsRemoveBody,
    /// The file was not removed.
    UploadsRemoveFailed,
    /// A picture in use cannot go.
    UploadsInUse,
    /// Settings tab.
    TabAppearance,
    /// Settings tab.
    TabAccessibility,
    /// Settings tab.
    TabVoiceVideo,
    /// Settings tab.
    TabTextImages,
    /// Settings tab.
    TabNotifications,
    /// Settings tab.
    TabKeybinds,
    /// Settings tab.
    TabStreamerMode,
    /// Settings tab.
    TabAdvanced,
    /// Settings tab.
    TabLogs,
    /// Settings tab.
    TabAbout,
    /// Voice & video section.
    SettingsDevices,
    /// "Theme".
    SettingsTheme,
    /// Notifications section heading.
    SettingsNotificationsHeading,
    /// Which messages alert you.
    SettingsLevel,
    /// Its description.
    SettingsLevelDesc,
    /// "Level for {server}".
    SettingsServerLevel,
    /// Its description.
    SettingsServerLevelDesc,
    /// Every message alerts.
    NotifyLevelAll,
    /// Only mentions alert.
    NotifyLevelMentions,
    /// Nothing alerts.
    NotifyLevelNothing,
    /// A server without a level of its own.
    NotifyFollowGlobal,
    /// The same, while the server admin's "{level}" counts.
    NotifyFollowServer,
    /// The Notifications page's channels section.
    SettingsChannelsHeading,
    /// The list of muted channels.
    SettingsMutedChannels,
    /// What a mute does.
    SettingsMutedChannelsDesc,
    /// No channel is muted.
    SettingsMutedChannelsEmpty,
    /// Ends a mute.
    SettingsUnmute,
    /// "Until {time}": the end of a mute, today.
    NotifyMutedUntil,
    /// The same on another day.
    NotifyMutedUntilDate,
    /// A listed channel that is gone, by its number.
    NotifyUnknownChannel,
    /// The list of channels with their own level.
    SettingsChannelLevels,
    /// What such a level does.
    SettingsChannelLevelsDesc,
    /// No channel has one.
    SettingsChannelLevelsEmpty,
    /// Takes a channel's own level away.
    SettingsLevelReset,
    /// Desktop notifications switch.
    SettingsDesktopNotifications,
    /// Its description.
    SettingsDesktopNotificationsDesc,
    /// Whether the system lets the app show notifications.
    SettingsPermission,
    /// It does.
    SettingsPermissionAllowed,
    /// It does not.
    SettingsPermissionBlocked,
    /// What to do about it.
    SettingsPermissionBlockedDesc,
    /// Opens the system's settings.
    SettingsPermissionAllow,
    /// The popup switch's description while the system blocks them.
    SettingsDesktopNotificationsBlocked,
    /// Unread badge switch.
    SettingsUnreadBadge,
    /// Its description.
    SettingsUnreadBadgeDesc,
    /// Flash taskbar switch.
    SettingsFlashTaskbar,
    /// Its description.
    SettingsFlashTaskbarDesc,
    /// Suppress @everyone and @here switch.
    SettingsSuppressEveryone,
    /// Its description.
    SettingsSuppressEveryoneDesc,
    /// The Notifications page's sounds section.
    SettingsSoundsHeading,
    /// The app sounds' volume.
    SettingsSoundVolume,
    /// "{percent}%".
    SettingsPercent,
    /// Which set of sounds plays.
    SettingsSoundStyle,
    /// The musical set.
    SettingsSoundModern,
    /// The plain set.
    SettingsSoundClassic,
    /// Over the sound tiles.
    SettingsSoundTiles,
    /// How the tiles work.
    SettingsSoundTilesDesc,
    /// The message sound's tile.
    SettingsSoundMessage,
    /// The mention sound's tile.
    SettingsSoundMention,
    /// The tile of a call that rings.
    SettingsSoundRing,
    /// The tile of the user's own call ringing at the others.
    SettingsSoundRingback,
    /// The tile of joins, leaves and moves.
    SettingsSoundJoinLeave,
    /// The tile of mute and deafen.
    SettingsSoundMuteDeafen,
    /// The tile of a call dropping and coming back.
    SettingsSoundConnection,
    /// "Play" (a tile's arrow).
    SettingsSoundPlay,
    /// "Stop" (the same, while it plays).
    SettingsSoundStop,
    /// A switch's on segment.
    SettingOn,
    /// "Edit".
    AccountNameEdit,
    /// "Save".
    AccountNameSave,
    /// "New username".
    AccountNameNew,
    /// "2 to 32 characters: letters, digits, '_', '.' and '-'.".
    AccountNameHint,
    /// "Username must be 2 to 32 characters.".
    AccountNameLength,
    /// "Username is reserved.".
    AccountNameReserved,
    /// "Username must not contain invisible characters.".
    AccountNameInvisible,
    /// "Username must start with a letter or digit.".
    AccountNameStart,
    /// "Username may only contain letters, digits, '_', '.' and '-'.".
    AccountNameChars,
    /// "Username has a combining mark that does not follow a letter.".
    AccountNameMark,
    /// "Username must not stack more than 2 combining marks.".
    AccountNameMarks,
    /// "That username is already taken.".
    AccountNameTaken,
    /// "The server did not accept that username.".
    AccountNameRefused,
    /// "Username changed. Sign in with it from now on.".
    AccountNameChanged,
    /// "Security".
    AccountSecurityHeading,
    /// "1 recommended step".
    AccountSecurityStep,
    /// "{count} recommended steps".
    AccountSecuritySteps,
    /// "All set".
    AccountSecurityAllSet,
    /// "Checking...".
    AccountSecurityLoading,
    /// "Unknown".
    AccountSecurityUnknown,
    /// "Could not load this. Try again.".
    AccountSecurityLoadFailed,
    /// "Enter your password".
    AccountSecurityOwnPassword,
    /// "Submit".
    AccountSecuritySubmit,
    /// "Close".
    AccountSecurityClose,
    /// "Done".
    AccountSecurityDone,
    /// "Copied".
    AccountSecurityCopied,
    /// "That password is not right.".
    AccountSecurityWrongPassword,
    /// "Password is required.".
    AccountSecurityPasswordNeeded,
    /// "Too many attempts. Wait a while, then try again.".
    AccountSecurityTooMany,
    /// A change got no answer.
    AccountUnconfirmed,
    /// The password change got no answer.
    AccountPasswordUnconfirmed,
    /// Turning two-factor on got no answer.
    AccountTwoFactorOnUnconfirmed,
    /// Turning two-factor off got no answer.
    AccountTwoFactorOffUnconfirmed,
    /// New recovery codes got no answer.
    AccountCodesUnconfirmed,
    /// A new recovery kit got no answer.
    AccountKitUnconfirmed,
    /// "That did not work. Check your connection and try again.".
    AccountSecurityFailed,
    /// Settings > Account text.
    AccountSecurityOthersStay,
    /// "Close without saving it?".
    AccountSecretTitle,
    /// Settings > Account text.
    AccountSecretBody,
    /// "Close anyway".
    AccountSecretClose,
    /// "Go back".
    AccountSecretStay,
    /// "Two-factor authentication".
    AccountTwoFactorTitle,
    /// "Enabled".
    AccountTwoFactorOn,
    /// "Disabled, anyone with your password can sign in".
    AccountTwoFactorOff,
    /// "Enable 2FA".
    AccountTwoFactorEnable,
    /// "Manage".
    AccountTwoFactorManage,
    /// "Add an extra layer of security to your account.".
    AccountTwoFactorAbout,
    /// "Scan this QR code with your authenticator app:".
    AccountTwoFactorScan,
    /// "Or enter this key by hand:".
    AccountTwoFactorEnterKey,
    /// "Copy key".
    AccountTwoFactorCopyKey,
    /// "Show setup link".
    AccountTwoFactorShowLink,
    /// "Save these backup codes now. You won't see them again:".
    AccountTwoFactorBackup,
    /// "Copy codes".
    AccountTwoFactorCopyCodes,
    /// "6-digit code".
    AccountTwoFactorCode,
    /// "Verify & activate".
    AccountTwoFactorVerify,
    /// "Please enter a valid 6-digit code.".
    AccountTwoFactorCodeInvalid,
    /// Settings > Account text.
    AccountTwoFactorCodeWrong,
    /// "This setup timed out. Cancel and start again.".
    AccountTwoFactorExpired,
    /// Settings > Account text.
    AccountTwoFactorChanged,
    /// "Your account is protected with 2FA.".
    AccountTwoFactorProtected,
    /// "Disable 2FA".
    AccountTwoFactorDisable,
    /// "2FA is required by this server and cannot be disabled.".
    AccountTwoFactorRequired,
    /// "Two-factor authentication enabled.".
    AccountTwoFactorNowOn,
    /// "Two-factor authentication disabled.".
    AccountTwoFactorNowOff,
    /// Settings > Account text.
    AccountCodesAbout,
    /// "Make new recovery codes".
    AccountCodesNew,
    /// "Recovery codes": the title over codes that still have to be saved.
    AccountCodesTitle,
    /// "Show": the hidden secret that still has to be saved.
    AccountSecretShow,
    /// "Save these recovery codes now. You won't see them again:".
    AccountCodesSave,
    /// "Recovery kit".
    AccountKitTitle,
    /// "Set up".
    AccountKitReady,
    /// "Used, you could be locked out if you lose your password".
    AccountKitUsed,
    /// Settings > Account text.
    AccountKitMissing,
    /// Settings > Account text.
    AccountKitAbout,
    /// "Create recovery kit".
    AccountKitCreate,
    /// "Replace recovery kit".
    AccountKitReplace,
    /// Settings > Account text.
    AccountKitSave,
    /// "Copy secret".
    AccountKitCopy,
    /// "Password".
    AccountPasswordTitle,
    /// "Set".
    AccountPasswordSet,
    /// "Change...".
    AccountPasswordChange,
    /// "Old password".
    AccountPasswordOld,
    /// "New password".
    AccountPasswordNew,
    /// "Confirm new password".
    AccountPasswordConfirm,
    /// "Change password".
    AccountPasswordSubmit,
    /// "Enter your current password.".
    AccountPasswordEnterOld,
    /// "New password must be at least 8 characters.".
    AccountPasswordShort,
    /// "Passwords do not match.".
    AccountPasswordMismatch,
    /// Settings > Account text.
    AccountPasswordRefused,
    /// "Password changed. Your other devices were signed out.".
    AccountPasswordChanged,
    /// Settings > Account text.
    AccountPasswordTokens,
    /// "Signed-in devices".
    AccountSignedInTitle,
    /// "1 device".
    AccountSignedInOne,
    /// "{count} devices".
    AccountSignedInCount,
    /// Settings > Account text.
    AccountSignedInAbout,
    /// "Could not load your devices.".
    AccountSignedInFailed,
    /// "This device".
    AccountSignedInThis,
    /// "This device".
    AccountSignedInNew,
    /// "This device".
    AccountSignedInNewOne,
    /// "This device".
    AccountSignedInNewCount,
    /// "{ip} · Last used {time}".
    AccountSignedInDetail,
    /// "Unknown IP".
    AccountSignedInNoIp,
    /// "OwnCord desktop".
    AccountSignedInDesktop,
    /// "{browser} on {os}".
    AccountSignedInBrowser,
    /// "Unknown device".
    AccountSignedInUnknown,
    /// "Sign out".
    AccountSignedInEnd,
    /// "Device signed out. It can no longer connect.".
    AccountSignedInEnded,
    /// "Failed to sign out the device.".
    AccountSignedInEndFailed,
    /// "Sign out everywhere".
    AccountSignedInAll,
    /// Settings > Account text.
    AccountSignedInAllWarning,
    /// "API tokens".
    AccountTokensTitle,
    /// Settings > Account text.
    AccountTokensAbout,
    /// "Created {created} · Last used {used}".
    AccountTokensDetail,
    /// "never".
    AccountTokensNever,
    /// "Revoke".
    AccountTokensRevoke,
    /// "API token revoked. It can no longer be used.".
    AccountTokensRevoked,
    /// "Failed to revoke the API token.".
    AccountTokensRevokeFailed,
    /// "Danger zone".
    AccountDeleteHeading,
    /// "Permanently delete your account and all associated data.".
    AccountDeleteAbout,
    /// "Delete account".
    AccountDeleteTitle,
    /// Settings > Account text.
    AccountDeleteWarning,
    /// "Confirm delete".
    AccountDeleteConfirm,
    /// Settings > Account text.
    AccountDeleteLastAdmin,
    /// "Account deleted.".
    AccountDeleteDone,
    /// "Unreviewed sign-in to your account".
    AccountSignInNoticeTitle,
    /// "{detail}, and {count} more".
    AccountSignInNoticeMore,
    /// "Review devices".
    AccountSignInNoticeReview,
    /// Privacy & safety text.
    PrivacyDmHeading,
    /// Privacy & safety text.
    PrivacyDmLoading,
    /// Privacy & safety text.
    PrivacyDmLoadFailed,
    /// Privacy & safety text.
    PrivacyRetry,
    /// Privacy & safety text.
    PrivacySaveFailed,
    /// Privacy & safety text.
    PrivacyRateLimited,
    /// Privacy & safety text.
    PrivacyAllowDms,
    /// Privacy & safety text.
    PrivacyAllowDmsDesc,
    /// Privacy & safety text.
    PrivacyRequests,
    /// Privacy & safety text.
    PrivacyRequestsDesc,
    /// Privacy & safety text.
    PrivacyRequestsDisabled,
    /// Privacy & safety text.
    PrivacyBlockedHeading,
    /// Privacy & safety text.
    PrivacyBlockedDesc,
    /// Privacy & safety text.
    PrivacyBlockedLoading,
    /// Privacy & safety text.
    PrivacyBlockedLoadFailed,
    /// Privacy & safety text.
    PrivacyBlockedEmpty,
    /// Privacy & safety text.
    PrivacyUnblock,
    /// Privacy & safety text.
    PrivacyUnknownUser,
    /// A switch's off segment.
    SettingOff,
    /// "Dark".
    ThemeDark,
    /// "Neon glow".
    ThemeNeonGlow,
    /// "Midnight".
    ThemeMidnight,
    /// "Gunmetal".
    ThemeGunmetal,
    /// "Light".
    ThemeLight,
    /// "Match my computer".
    ThemeSystem,
    /// "Input device".
    SettingsInputDevice,
    /// "Output device".
    SettingsOutputDevice,
    /// Slider: how loud the microphone goes out.
    SettingsInputVolume,
    /// Slider: how loud a call plays here.
    SettingsOutputVolume,
    /// The OS default device.
    SettingsDeviceDefault,
    /// A saved device that is not plugged in ({name}).
    SettingsDeviceMissing,
    /// Keybinds group heading.
    KeybindsNavigation,
    /// Keybinds group heading.
    KeybindsMessages,
    /// Keybinds row.
    KeybindsQuickSwitcher,
    /// Keybinds row.
    KeybindsNextChannel,
    /// Keybinds row.
    KeybindsCloseOverlay,
    /// Keybinds row.
    KeybindsEditLast,
    /// When the edit-last key works.
    KeybindsEditLastNote,
    /// Keybinds row.
    KeybindsZoom,
    /// Keybinds: voice keys.
    VoiceKeysHeading,
    /// Keybinds: voice keys.
    VoiceKeysEverywhere,
    /// Keybinds: voice keys.
    VoiceKeysPortal,
    /// Keybinds: voice keys.
    VoiceKeysHereOnly,
    /// Keybinds: voice keys.
    VoiceKeysSetUp,
    /// Keybinds: voice keys.
    VoiceKeysSystem,
    /// Keybinds: voice keys.
    VoiceKeysWhere,
    /// Keybinds: voice keys.
    VoiceKeysUnnamed,
    /// Keybinds: voice keys.
    VoiceKeysRefused,
    /// Keybinds: voice keys.
    VoiceKeysCancelled,
    /// Keybinds: voice keys.
    VoiceKeysFailed,
    /// Keybinds: voice keys.
    VoiceKeyTalk,
    /// Keybinds: voice keys.
    VoiceKeyHeld,
    /// Keybinds: voice keys.
    VoiceKeyNotPressed,
    /// Keybinds: voice keys.
    VoiceKeyUnavailable,
    /// Keybinds: voice keys.
    VoiceKeyNotSet,
    /// Keybinds: voice keys.
    VoiceKeySetInDesktop,
    /// Keybinds: voice keys.
    VoiceKeyChange,
    /// Keybinds: voice keys.
    VoiceKeyClear,
    /// Keybinds: voice keys.
    VoiceKeyReset,
    /// Keybinds: voice keys.
    VoiceKeySet,
    /// Keybinds: voice keys.
    VoiceKeyPress,
    /// Keybinds: voice keys.
    VoiceKeyPressFunction,
    /// Keybinds: voice keys.
    VoiceKeyAsking,
    /// Keybinds: voice keys.
    VoiceKeyTaken,
    /// Keybinds: voice keys.
    VoiceKeyUsedBy,
    /// Keybinds: voice keys.
    VoiceKeyTalkOff,
    /// Keybinds: voice keys.
    VoiceKeyRelease,
    /// Keybinds: voice keys.
    VoiceKeyReleaseDesc,
    /// Keybinds: voice keys.
    VoiceKeyMs,
    /// Keybinds: voice keys.
    VoiceKeyDisconnect,
    /// Keybinds: voice keys.
    VoiceKeyDisconnectDesc,
    /// Keybinds: voice keys.
    KeybindsCommunication,
    /// About section.
    SettingsAboutApp,
    /// "Version".
    SettingsAboutVersion,
    /// "Licence".
    SettingsAboutLicence,
    /// The app's licence.
    SettingsAboutLicenceValue,
    /// "Unmute" (the mic button while muted).
    Unmute,
    /// "Undeafen" (the deafen button while deafened).
    Undeafen,
    /// The mic button under a moderator's mute.
    MutedByModerator,
    /// The mic button in the AFK channel.
    MicAfkLocked,
    /// The mic button while push-to-talk keeps the microphone closed.
    MicWaitsForKey,
    /// The toast in a call whose push-to-talk has no key that can be seen.
    TalkNotWorking,
    /// The deafen button under a moderator's deafen.
    DeafenedByModerator,
    /// What opens the microphone: speaking or a key.
    MicInputMode,
    /// What the two input modes do.
    MicInputModeDesc,
    /// The input mode that opens the microphone on speech.
    MicModeVoice,
    /// Push-to-talk is on without a key.
    MicModeNoKey,
    /// Push-to-talk is on where no key can be seen.
    MicModeUnseen,
    /// The microphone settings' first heading (UI-60).
    MicSensitivityHeading,
    /// When the microphone opens.
    MicSensitivity,
    /// Its explanation.
    MicSensitivityDesc,
    /// The client finds the level itself.
    MicAutomatic,
    /// The user sets the level.
    MicManual,
    /// A refused join: the channel has no room.
    VoiceChannelFull,
    /// A refused join: the user may not join.
    VoiceJoinForbidden,
    /// A refused join, for any other reason.
    VoiceJoinRefused,
    /// A join refused because the keyring did not give the identity key.
    VoiceIdentityUnavailable,
    /// A join refused because the saved identity key does not parse.
    VoiceIdentityDamaged,
    /// The server ended the call.
    VoiceKicked,
    /// The call goes on on another device of the account.
    VoiceElsewhere,
    /// Moved to `{channel}` for being idle.
    VoiceMovedAfk,
    /// `{name}` moved the user to `{channel}`.
    VoiceMovedBy,
    /// Moved to `{channel}`.
    VoiceMoved,
    /// The AFK channel when its name is unknown.
    VoiceAfkUnnamed,
    /// The microphone in use went away.
    VoiceInputSwitched,
    /// The speakers in use went away.
    VoiceOutputSwitched,
    /// No microphone is connected.
    VoiceNoInput,
    /// No speakers are connected.
    VoiceNoOutput,
    /// The microphone does not open.
    VoiceInputFailed,
    /// The speakers do not open.
    VoiceOutputFailed,
    /// The microphone could not be sent to the call.
    VoiceMicNotSent,
    /// The level the microphone opens at: `{db}`.
    MicDecibels,
    /// That level before the client knows it.
    MicDecibelsUnknown,
    /// The level bar is empty: muted in a call.
    MicLevelMuted,
    /// The level bar is empty: nothing comes from the microphone.
    MicLevelNone,
    /// The microphone settings' second heading.
    MicProcessingHeading,
    /// Noise suppression.
    MicNoise,
    /// Its explanation.
    MicNoiseDesc,
    /// The usual amount.
    MicNoiseNormal,
    /// Everything that is not speech.
    MicNoiseStrong,
    /// Echo cancellation.
    MicEcho,
    /// Its explanation.
    MicEchoDesc,
    /// Automatic gain control.
    MicAutoGain,
    /// Its explanation.
    MicAutoGainDesc,
    /// The volume menu's reset row (UI-57).
    VolumeReset,
    /// Its mute switch.
    VolumeMuteForMe,
    /// A participant muted on this device only.
    ParticipantMutedForYou,
    /// The voice password dialog's title (UI-59).
    VoicePasswordTitle,
    /// Its explanation: `{channel}`.
    VoicePasswordHelp,
    /// The field's label.
    VoicePasswordField,
    /// Its main button.
    VoicePasswordJoin,
    /// The password was wrong.
    VoicePasswordWrong,
    /// The server takes no more tries for a while.
    VoicePasswordTooMany,
    /// A voice channel whose name is not known.
    VoiceChannelUnnamed,
    /// A join got no answer.
    VoiceJoinNoAnswer,
    /// The top bar's ping in words (UI-58): `{ms}`, `{quality}`.
    CallPingQuality,
    /// Call quality "Good".
    QualityGood,
    /// Call quality "Fair".
    QualityFair,
    /// Call quality "Poor".
    QualityPoor,
    /// Call quality "Bad".
    QualityBad,
    /// The voice panel's ping, which opens the connection card (UI-66).
    LinkOpen,
    /// The connection card's title.
    LinkTitle,
    /// After the big ping.
    LinkPing,
    /// The graph's left edge under a minute: `{count}`.
    LinkSecondsAgo,
    /// The graph's left edge from a minute on: `{count}`.
    LinkMinutesAgo,
    /// The graph's right edge.
    LinkNow,
    /// What this client sends.
    LinkUpload,
    /// What this client receives.
    LinkDownload,
    /// A direction that carries nothing now.
    LinkIdle,
    /// One packet so far.
    LinkOnePacket,
    /// Packets so far: `{count}`.
    LinkPackets,
    /// No packet so far.
    LinkNoPackets,
    /// Before the totals.
    LinkSession,
    /// The Room Info block's title (UI-66): `{name}`, in capitals.
    RoomInfoTitle,
    /// The row of how many people are in it.
    RoomInfoUsers,
    /// People in a channel with a limit: `{count}`, `{max}`.
    RoomInfoUsersOf,
    /// The row of the microphone's sound.
    RoomInfoAudio,
    /// The server's name for the least data.
    RoomInfoAudioLow,
    /// The server's name for the default sound.
    RoomInfoAudioMedium,
    /// The server's name for the best sound.
    RoomInfoAudioHigh,
    /// A bit rate: `{kbps}`.
    RoomInfoKbps,
    /// No sound setting came.
    RoomInfoNotKnown,
    /// The row of how the call is secured.
    RoomInfoSecurity,
    /// The call has no end-to-end encryption.
    RoomInfoUnsecured,
    /// People whose key is not trusted: `{count}`.
    RoomInfoBlocked,
    /// People with a new key: `{count}`.
    RoomInfoNewKey,
    /// The user's own shield (UI-67): `{number}`.
    ShieldOwn,
    /// The same key as before: `{number}`.
    ShieldVerified,
    /// The first key of somebody: `{number}`.
    ShieldFirstSight,
    /// A key not seen before: `{number}`.
    ShieldChanged,
    /// A key that waits for the user's trust.
    ShieldBlocked,
    /// No key, or one that does not check out.
    ShieldUnverified,
    /// The saved keys are not readable.
    ShieldUnknown,
    /// The dialog with a person's keys (UI-67): `{name}`.
    TrustedKeysTitle,
    /// Its explanation: `{name}`.
    TrustedKeysHelp,
    /// The key used in the call.
    TrustedKeysInCall,
    /// The key used in the call, not confirmed.
    TrustedKeysInCallChanged,
    /// A key not used in the call.
    TrustedKeysOlder,
    /// Confirms a key.
    TrustedKeysConfirm,
    /// Forgets a key.
    TrustedKeysForget,
    /// No keys: `{name}`.
    TrustedKeysNone,
    /// The keys could not be read.
    TrustedKeysUnreadable,
    /// Confirming failed.
    TrustedKeysConfirmFailed,
    /// Forgetting failed.
    TrustedKeysForgetFailed,
    /// A change to the keys is not on disk.
    TrustedKeysNotSaved,
    /// Closes the dialog.
    TrustedKeysDone,
    /// The warning about a blocked person.
    IdentityTitle,
    /// What it means.
    IdentityHelp,
    /// What trusting does.
    IdentityNote,
    /// The person's row.
    IdentityPerson,
    /// The new key's row.
    IdentityNewKey,
    /// Trusts the key.
    IdentityTrust,
    /// Trusting failed.
    IdentityTrustFailed,
    /// Somebody uses a new key: `{name}`.
    VoicePeerKeyChanged,
    /// The row of the connection's quality.
    RoomInfoQuality,
    /// Lost audio: `{percent}`.
    RoomInfoLoss,
    /// No quality yet.
    RoomInfoNotMeasured,
    /// The row of who shows what.
    RoomInfoStreams,
    /// Nobody shows anything.
    RoomInfoNoStreams,
    /// Somebody's screen: `{name}`.
    RoomInfoScreen,
    /// Somebody's camera: `{name}`.
    RoomInfoCamera,
    /// The user among the streams.
    RoomInfoYou,
    /// A voice participant a moderator muted (UI-56).
    ParticipantMutedByModerator,
    /// A voice participant a moderator deafened.
    ParticipantDeafenedByModerator,
    /// A voice participant who deafened themselves.
    ParticipantDeafened,
    /// "Voice connected" (voice panel row 1, UI-11).
    VoiceConnected,
    /// "Connecting…": the join or the room is on its way.
    VoiceConnecting,
    /// "Securing…": in the room, the call key not in use yet.
    VoiceSecuring,
    /// "Reconnecting…".
    VoiceReconnecting,
    /// The room could not be joined.
    VoiceJoinFailed,
    /// The room was lost and could not be joined again.
    VoiceLost,
    /// End-to-end encryption could not be set up.
    VoiceNotSecured,
    /// The media server ended the call.
    VoiceDisconnected,
    /// "Secured" (the chip).
    VoiceSecured,
    /// "End-to-end encrypted" (the chip's tooltip).
    VoiceSecuredTooltip,
    /// "{ms} ms" (the ping).
    VoicePing,
    /// "Camera".
    VoiceCamera,
    /// "Screenshare".
    VoiceScreenShare,
    /// "Share music".
    VoiceMusic,
    /// "Disconnect" (the panel's leave button).
    VoiceLeave,
    /// "Not available yet" (buttons of features not built yet).
    VoiceNotAvailable,
    /// "Unknown member": a voice participant the member list lacks.
    VoiceUnknownMember,
    /// "Stage": one video large, the others small below it (UI-68).
    CallStage,
    /// "Grid".
    CallGrid,
    /// Why Stage cannot be used.
    CallStageHint,
    /// The edge between the call and its chat.
    CallChatResize,
    /// "Chat": the chat beside the call.
    CallChat,
    /// "View": the call view's menu.
    CallView,
    /// A View menu entry.
    CallViewPeople,
    /// A View menu entry.
    CallViewSelf,
    /// A View menu entry.
    CallViewStrip,
    /// Who shares a screen.
    CallSharingOne,
    /// Who shares a screen.
    CallSharingMe,
    /// Who shares a screen.
    CallSharingMore,
    /// "Deafen" under its button.
    CallDeafen,
    /// "Camera" under its button.
    CallCamera,
    /// The camera button while it is on.
    CallCameraOff,
    /// "Turn on camera".
    CallCameraOn,
    /// The user's own tile until its first picture.
    CallCameraStarting,
    /// The arrow on the camera button.
    CallCameraPick,
    /// The first entry of the camera list.
    CallCameraDefault,
    /// The camera list without a camera.
    CallCameraNone,
    /// "People" under its button.
    CallPeople,
    /// "Leave" under its button.
    CallLeaveShort,
    /// The call bar's middle: channel and people.
    CallLine,
    /// A shared screen that is not watched.
    CallWatch,
    /// A camera that does not play.
    CallShowCamera,
    /// Stops a stream.
    CallStopWatching,
    /// Stops somebody's camera.
    CallStopCamera,
    /// Pins a tile.
    CallPin,
    /// Unpins a tile.
    CallUnpin,
    /// A tile over the whole screen.
    CallFullScreen,
    /// Back from it.
    CallExitFullScreen,
    /// A tile menu entry.
    CallMenuFullScreen,
    /// A tile menu entry.
    CallToStage,
    /// A tile menu entry.
    CallOffStage,
    /// A tile's size.
    CallSmall,
    /// A tile's size.
    CallMedium,
    /// A tile's size.
    CallLarge,
    /// Opens the direct message with somebody.
    CallMessage,
    /// Hides the user's own tile.
    CallHideSelf,
    /// A video without the call's encryption.
    CallRefused,
    /// The call view of a call with nobody else.
    CallAlone,
    /// Shows a tile in a window of its own.
    CallPopOut,
    /// In place of a tile that is in a window of its own.
    CallPoppedOut,
    /// Brings that tile back.
    CallBringBack,
    /// Shows the whole call in a window of its own.
    CallPopOutAll,
    /// Brings the whole call back.
    CallBringBackAll,
    /// Keeps a pop-out window over the others.
    CallKeepAbove,
    /// No longer keeps it there.
    CallKeepAboveOff,
    /// Closes a pop-out window.
    CallCloseWindow,
    /// The title of a pop-out window, for the taskbar.
    CallWindowTitle,
    /// Why there is no camera.
    CameraNoCamera,
    /// Why there is no camera.
    CameraDenied,
    /// Why there is no camera.
    CameraBusy,
    /// Why there is no camera.
    CameraUnsupported,
    /// Why there is no camera.
    CameraStopped,
    /// Why there is no camera.
    CameraFailed,
    /// Why there is no camera.
    CameraNotAllowed,
    /// Why there is no camera.
    CameraNotSent,
    /// The preview until its first picture.
    CameraOpening,
    /// The channel shows as many videos as it takes.
    CameraLimit,
    /// The server did not take the camera.
    CameraRefused,
    /// Camera section of Voice & video.
    CameraHeading,
    /// The camera to use.
    CameraDevice,
    /// In the box of the preview while it is closed.
    CameraOff,
    /// Opens the preview.
    CameraPreview,
    /// Closes it.
    CameraStopPreview,
    /// Row.
    CameraMirror,
    /// Its note.
    CameraMirrorDesc,
    /// Row.
    CameraQuality,
    /// A camera quality.
    CameraLow,
    /// What it is.
    CameraLowDesc,
    /// A camera quality.
    CameraMedium,
    /// What it is.
    CameraMediumDesc,
    /// A camera quality.
    CameraHigh,
    /// What it is.
    CameraHighDesc,
    /// A camera quality.
    CameraSource,
    /// What it is.
    CameraSourceDesc,
    /// Row.
    CameraAutoPlay,
    /// Its note.
    CameraAutoPlayDesc,
    /// Row.
    VideoFormat,
    /// Its note.
    VideoFormatDesc,
    /// Row.
    GraphicsCard,
    /// Its note.
    GraphicsCardDesc,
    /// Its note: the picked card is not in this PC.
    GraphicsCardMissing,
    /// Its note: the app did not start on the picked card.
    GraphicsCardFailed,
    /// The system chooses.
    GraphicsCardAuto,
    /// A choice made by the app.
    SettingAutomatic,
    /// A video format.
    VideoFormatVp8,
    /// A video format.
    VideoFormatH264,
    /// A video format.
    VideoFormatVp9,
    /// Keybinds row.
    KeybindsToggleCamera,
    /// When it works.
    KeybindsInCallNote,
    /// Keybinds row.
    KeybindsFullScreen,
    /// When it works.
    KeybindsFullScreenNote,
    /// "LIVE": someone shares their screen.
    Live,
    /// "Close".
    Close,
    /// "Dismiss notification" (a toast's close button).
    ToastDismiss,
    /// "Copied" (a message's text).
    ToastCopied,
    /// "Link copied" (a web link's address).
    ToastLinkCopied,
    /// A download was saved; `{name}`.
    DownloadSaved,
    /// Opens the saved file.
    DownloadOpen,
    /// Shows the saved file in the file manager.
    DownloadShowInFolder,
    /// "Message link copied".
    ToastMessageLinkCopied,
    /// "Message pinned".
    ToastPinned,
    /// "Message unpinned".
    ToastUnpinned,
    /// "Failed to pin message".
    ToastPinFailed,
    /// "Failed to unpin message".
    ToastUnpinFailed,
    /// "Couldn't delete the message".
    ToastDeleteFailed,
    /// "Couldn't edit the message".
    ToastEditFailed,
    /// No save dialog can be opened.
    SaveUnavailable,
    /// An edit got no answer and the reader has moved on.
    ToastEditUnconfirmed,
    /// The message being edited was deleted.
    ToastEditDeleted,
    /// The row of the message being edited was let go.
    ToastEditRowGone,
    /// "This message has reached the reaction limit (20)".
    ReactionLimit,
    /// "Slow down! Please wait before reacting again."
    ReactionSlowDown,
    /// "Couldn't change your reaction".
    ReactionFailed,
    /// "You can't add reactions in this channel".
    ReactionChannelLocked,
    /// "You can't add reactions until {time}".
    ReactionTimedOut,
    /// "Too many Mark Unread requests. Slow down."
    MarkUnreadSlowDown,
    /// "Couldn't mark it unread."
    MarkUnreadFailed,
    /// "Couldn't mark it unread. Check your connection."
    MarkUnreadNotSent,
    /// A jump to a channel that is gone or hidden.
    JumpChannelGone,
    /// A jump to a message that was deleted.
    JumpGone,
    /// A jump whose history could not be read.
    JumpFailed,
    /// "User ID copied".
    ToastUserIdCopied,
    /// "Failed to create DM".
    DmCreateFailed,
    /// "You can't message this user right now."
    DmRefused,
    /// "You no longer have access to this channel, or it was deleted"
    ChatChannelGone,
    /// "This conversation was closed"
    DmClosedElsewhere,
    /// "You're no longer in this group conversation"
    DmGroupLeft,
    /// "Mark As Read" (a DM's menu).
    DmMarkRead,
    /// "Mute Conversation"
    DmMute,
    /// "Unmute Conversation"
    DmUnmute,
    /// "Show/Hide" (tray menu).
    TrayShowHide,
    /// "Quit" (tray menu).
    TrayQuit,
    /// "OwnCord" (tray tooltip).
    TrayTooltip,
    /// "OwnCord — 1 unread mention".
    TrayTooltipUnreadOne,
    /// "OwnCord — {count} unread mentions".
    TrayTooltipUnread,
    /// "{author} in {place}" (notification title).
    NoticeInPlace,
    /// "{author} mentioned you in {place}" (notification title).
    NoticeMentioned,
    /// "New message in {place}" (notification title without an author).
    NoticeNewIn,
    /// "You were mentioned in {place}" (notification title without an author).
    NoticeMentionedIn,
    /// "{channel} › {thread}" (a followed thread's place).
    NoticeInThread,
    /// "Channel {id}": the name of a channel the client does not know.
    NoticeChannelFallback,
    /// "Spoiler": what a hidden spoiler shows in a notification
    /// body and in a search result.
    NoticeSpoiler,
    /// "(spoiler)": what a hidden spoiler shows in a list's one-line
    /// preview.
    SpoilerHidden,
    /// "sent an attachment" (notification body).
    NoticeAttachmentOne,
    /// "sent {count} attachments" (notification body).
    NoticeAttachmentOther,
    /// "OwnCord" (notification title in streamer mode).
    NoticeStreamerTitle,
    /// "Image unavailable": a picture that did not load.
    ImageUnavailable,
    /// A picture over the size the client draws.
    ImageTooLarge,
    /// "Retry image": loads a failed picture again.
    RetryImage,
    /// "Download" (a file card's button and name, UI-19).
    Download,
    /// "Downloading {percent}%".
    Downloading,
    /// "Download failed".
    DownloadFailed,
    /// "Download failed: server returned {status}".
    DownloadFailedStatus,
    /// "Download failed: no connection".
    DownloadNoConnection,
    /// "Download failed: the file is too large".
    DownloadTooLarge,
    /// "Download failed: the file could not be written".
    DownloadNotWritten,
    /// "Copy Image" (a picture's menu).
    PictureCopy,
    /// "Copy Link".
    PictureCopyLink,
    /// "Open Link".
    PictureOpenLink,
    /// "Save Image".
    PictureSave,
    /// Notice after Copy Image.
    PictureCopied,
    /// Notice when Copy Image did not work.
    PictureCopyFailed,
    /// Notice after Copy Link.
    PictureLinkCopied,
    /// "Spoiler": the cover of a picture marked as one.
    PictureSpoiler,
    /// "GIF": the mark on an animated picture.
    GifMark,
    /// "Play GIF".
    GifPlay,
    /// "Pause GIF".
    GifPause,
    /// "Deleted sticker: Wave": a sticker the server no longer has.
    StickerDeleted,
    /// "Sticker: Wave": a quote of a sticker message.
    StickerQuote,
    /// "Play" (an audio clip).
    ClipPlay,
    /// "Pause" (an audio clip).
    ClipPause,
    /// "Mute clips".
    ClipMute,
    /// "Unmute clips".
    ClipUnmute,
    /// "Can't play this file".
    ClipFailed,
    /// "Open in your video player".
    VideoOpen,
    /// "Opening {percent}%".
    VideoOpening,
    /// "Can't open this video".
    VideoFailed,
    /// "Play on YouTube".
    YouTubePlay,
    /// "Play on YouTube opens your browser".
    YouTubeNote,
    /// "YouTube Video" (a video card without a title).
    YouTubeFallbackTitle,
    /// "Preview unavailable" (a page preview from another site failed).
    PreviewFailed,
    /// "Retry preview".
    PreviewRetry,
    /// "Load external content from {host}" (an item from another site that
    /// has not loaded, UI-21).
    ExternalLoad,
    /// "Zoom in" (image viewer, UI-22).
    ViewerZoomIn,
    /// "Zoom out".
    ViewerZoomOut,
    /// "{percent}%": the viewer's zoom.
    ViewerZoom,
    /// "Fit to window".
    ViewerFit,
    /// "Copy image".
    ViewerCopy,
    /// "Copy link": the viewer's Copy where the clipboard takes no images.
    ViewerCopyLink,
    /// "Save".
    ViewerSave,
    /// "Open original in browser".
    ViewerOpen,
    /// "Previous image".
    ViewerPrevious,
    /// "Next image".
    ViewerNext,
    /// "{index} of {total}".
    ViewerPosition,
    /// "{width} × {height}": a picture's size in pixels.
    ViewerDimensions,
    /// "Full-size image unavailable".
    ViewerFullFailed,
    /// "Load external content on this server?"
    ExternalConsentTitle,
    /// The consent dialog's line about the IP address.
    ExternalConsentBody,
    /// "Load automatically on this server".
    ExternalConsentAuto,
    /// "Ask each time".
    ExternalConsentAsk,
    /// "New message" (notification body in streamer mode).
    NoticeStreamerBody,
    /// "{name} (BOT)": a webhook's byline in a notification title.
    NoticeWebhookTagged,
    /// "Webhook": the byline of a webhook whose name is empty.
    NoticeWebhookUnknown,
    /// "{name} is calling you": the notification of a call that rings.
    NoticeCalling,
    /// "Missed call from {name}": a notification, and a toast.
    NoticeMissedCall,
    /// A call from a group that a newer call replaced: `{name}`.
    CallMissedGroup,
    /// A call before the other person accepted the message request:
    /// `{name}`.
    CallNeedsAcceptance,
    /// The notice above the composer of a DM whose request may wait.
    DmWaiting,
    /// Its second line.
    DmWaitingCalls,
    /// A call button's tooltip there.
    DmWaitingCall,
    /// A DM row's mark: it rings here.
    DmMarkIncoming,
    /// A DM row's mark: somebody is in its call.
    DmMarkInCall,
    /// The call button on a person's row.
    DmPeopleCall,
    /// The person of [`Self::CallNeedsAcceptance`] when their name is
    /// unknown.
    CallOtherPerson,
    /// A voice room is close to the server's limit: `{name}`, `{users}`,
    /// `{limit}`.
    VoiceRoomNearLimit,
    /// A voice room is large and the server has no limit: `{name}`,
    /// `{users}`, `{measured}`.
    VoiceRoomNoLimit,
    /// A voice room whose name is unknown.
    VoiceRoomUnnamed,
    /// A moderator's action or a status line the server refused.
    VoiceActionForbidden,
    /// A moderator's action or a status line that did not go through.
    VoiceActionFailed,
    /// "Open" (the click action of a notification).
    NoticeOpen,
    /// "Back to sign in" (code step, UI-02).
    TotpBack,
    /// "Copy" (certificate fingerprint, UI-03).
    CertCopy,
    /// "@unknown-user": a user mention that resolves to no member.
    MentionUnknownUser,
    /// "@deleted-role": a role mention that resolves to no role.
    MentionDeletedRole,
    /// "Copy" on a code block.
    CodeCopy,
    /// "Copied!" on a code block, just after the click.
    CodeCopied,
    /// "Go to {channel}": the tooltip of a channel mention.
    ChannelGoTo,
    /// "Jump to message in {channel}": the tooltip of a pasted message link.
    MessageJumpIn,
    /// "{channel} › Jump": a pasted message link.
    MessageLinkJump,
    /// "now" (`<t:..:R>`).
    RelNow,
    /// "in {amount}" (`<t:..:R>`).
    RelIn,
    /// "{amount} ago" (`<t:..:R>`).
    RelAgo,
    /// "1 second" (`<t:..:R>`).
    RelSecond,
    /// "{n} seconds" (`<t:..:R>`).
    RelSeconds,
    /// "1 minute" (`<t:..:R>`).
    RelMinute,
    /// "{n} minutes" (`<t:..:R>`).
    RelMinutes,
    /// "1 hour" (`<t:..:R>`).
    RelHour,
    /// "{n} hours" (`<t:..:R>`).
    RelHours,
    /// "1 day" (`<t:..:R>`).
    RelDay,
    /// "{n} days" (`<t:..:R>`).
    RelDays,
    /// "1 month" (`<t:..:R>`).
    RelMonth,
    /// "{n} months" (`<t:..:R>`).
    RelMonths,
    /// "1 year" (`<t:..:R>`).
    RelYear,
    /// "{n} years" (`<t:..:R>`).
    RelYears,
    /// "Copied".
    CertCopied,
    /// The optional compare field's label.
    CertCompareLabel,
    /// The compare field's placeholder.
    CertComparePlaceholder,
    /// The pasted fingerprint equals the shown one.
    CertCompareMatch,
    /// The pasted fingerprint differs.
    CertCompareMismatch,
    /// The tick box a changed certificate needs before Accept.
    CertCheckedWithOwner,
    /// "Servers" (saved-server list heading, UI-01).
    ServersHeading,
    /// The saved-server list is empty.
    ServersEmpty,
    /// "Add Server".
    ServersAdd,
    /// The sign-in screen's button to the server shown before; `{server}`.
    BackToServer,
    /// The + button after the server tabs (UI-47).
    AddMenu,
    /// Its row for a new server.
    AddMenuAdd,
    /// Its row for an invite, and that dialog's title.
    AddMenuJoin,
    /// The join dialog's field.
    JoinLabel,
    /// The join dialog's example.
    JoinPlaceholder,
    /// The join dialog's button.
    JoinContinue,
    /// What was pasted is no invite.
    JoinInvalid,
    /// A pasted invite whose server is not known.
    InviteJoin,
    /// A pasted invite: "Join {server}".
    InviteJoinServer,
    /// A pasted invite for a server the user is signed in to.
    InviteAlreadyIn,
    /// The code step took too long, or had too many wrong codes.
    ErrorTotpExpired,
    /// The last recovery code was used.
    RecoveryCodesNone,
    /// "Recovery codes left: {count}..."
    RecoveryCodesLeft,
    /// Remember password was ticked and nothing could be saved.
    PasswordNotSaved,
    /// The system keychain did not open.
    NoKeychain,
    /// A log out left something behind on this PC.
    LogOutNotRemoved,
    /// The server did not get the log out.
    LogOutNotTold,
    /// A removed server left something behind on this PC.
    ServerNotCleared,
    /// A saved server's row: "{user} \u{b7} {when}".
    ServerLastUser,
    /// A saved server never connected to.
    ServerNever,
    /// Server menu (UI-48): opens Settings on Notifications.
    ServerNotifications,
    /// Server tab menu (UI-49).
    ServerMarkRead,
    /// Server tab menu.
    ServerCopyAddress,
    /// Server tab menu; asks first.
    ServerRemoveAsk,
    /// The first-run import card's title (UI-34).
    ImportTitle,
    /// "We found the OwnCord app on this PC with {count} servers."
    ImportFound,
    /// The same with one server.
    ImportFoundOne,
    /// "+{count} more" under the first five offered servers.
    ImportMore,
    /// The line about pins coming along.
    ImportPinsCome,
    /// The line about passwords.
    ImportNoPasswords,
    /// "Not now" on the import card.
    ImportNotNow,
    /// "Import {count} servers".
    ImportButton,
    /// The same for one server.
    ImportButtonOne,
    /// "{count} servers imported" (done state).
    ImportDoneImported,
    /// The same for one server.
    ImportDoneImportedOne,
    /// ", {count} already here" after the imported count.
    ImportDoneAlready,
    /// A row's "Imported" mark.
    ImportRowImported,
    /// A row's "Already here" mark.
    ImportRowAlready,
    /// A row that was not added.
    ImportRowSkipped,
    /// The done state's note.
    ImportDoneNote,
    /// The done state's warning when pins did not come along.
    ImportDonePinsMissed,
    /// The done state's line when settings came along.
    ImportDoneSettings,
    /// "Done" on the import card.
    ImportDone,
    /// The link under Add Server that brings the card back.
    ImportLink,
    /// Advanced section.
    AdvancedGeneral,
    /// Row label.
    DeveloperMode,
    /// What Developer mode adds.
    DeveloperModeDesc,
    /// Row label.
    CloseToTray,
    /// What Close to tray does.
    CloseToTrayDesc,
    /// Advanced section: the import.
    ImportHeading,
    /// What the import brings over.
    ImportDesc,
    /// Advanced: the button that opens the import card.
    ImportOpen,
    /// Advanced section.
    StorageHeading,
    /// Row label.
    ClearImages,
    /// What Clear image cache does.
    ClearImagesDesc,
    /// Row label.
    ClearLogs,
    /// What Clear log files does.
    ClearLogsDesc,
    /// Row label.
    ClearAll,
    /// What Clear all cache & restart does.
    ClearAllDesc,
    /// The button of Clear all cache & restart.
    CacheClearRestart,
    /// That button after the first click.
    CacheClearConfirm,
    /// The clear button.
    CacheClear,
    /// The clear button while it runs.
    CacheClearing,
    /// The clear button after it worked.
    CacheCleared,
    /// The clear button after a file could not be removed.
    CacheClearFailed,
    /// The row menu's tooltip.
    ServersMenu,
    /// "Remove server" (row menu).
    ServersRemove,
    /// The remove confirmation's title.
    ServersRemoveTitle,
    /// The remove confirmation; `{name}` is the server.
    ServersRemoveBody,
    /// "Remove".
    ServersRemoveConfirm,
    /// The pins file did not load; sign-in is off (`{path}`).
    SavedPinsUnreadable,
    /// Toast: a saved file can't be written.
    SaveFailing,
    /// Sign-in: a folder of saved files can't be used: `{path}`.
    SavedFolderUnusable,
    /// The saved-server file did not load (`{path}`).
    SavedServersUnreadable,
    /// The voice peer pin file did not load; voice is off (`{path}`).
    SavedVoicePinsUnreadable,
    /// The settings file did not load; defaults this run (`{path}`).
    SavedSettingsUnreadable,
    /// A saved file from a newer version (`{path}`).
    SavedFileNewer,
    /// "Server Name".
    ServersAddNameLabel,
    /// "My Server".
    ServersAddNamePlaceholder,
    /// "Host Address".
    ServersAddHostLabel,
    /// The typed address does not parse.
    ServersAddInvalidHost,
    /// The server is saved already.
    ServersAddDuplicate,
    /// The list holds the most servers it can.
    ServersAddFull,
    /// The tagline under the logo.
    BrandTagline,
    /// The server-tab overflow button, "+{count}" (UI-08).
    TabsMore,
    /// A reply whose original is gone or not loaded (UI-26).
    ReplyDeleted,
    /// A reply to a message with attachments and no text, "Attachment" (UI-26).
    ReplyAttachment,
    /// The hover bar's Reply.
    ActionReply,
    /// The top bar's pin button (UI-29).
    PinsToggle,
    /// The pins panel's title.
    PinsTitle,
    /// The pins panel's close button.
    PinsClose,
    /// The thread header's menu button.
    ThreadMore,
    /// "in #general", under a thread's name.
    ThreadIn,
    /// A thread's state words.
    ThreadArchived,
    /// Locked by a moderator.
    ThreadLocked,
    /// The thread menu's entries.
    ThreadRename,
    /// The thread menu's entry that opens the hide times.
    ThreadHideAfter,
    /// A hide time: an hour.
    ThreadHideHour,
    /// A hide time: a day.
    ThreadHideDay,
    /// A hide time: three days.
    ThreadHideDays,
    /// A hide time: a week.
    ThreadHideWeek,
    /// The thread menu's Unfollow in the sidebar.
    ThreadUnfollow,
    /// The rest of a channel's followed threads: `{n}` more.
    ThreadMoreFollowed,
    /// Folds that rest again.
    ThreadFewerFollowed,
    /// A thread's pin button.
    ThreadPins,
    /// Archive.
    ThreadArchive,
    /// Unarchive.
    ThreadUnarchive,
    /// Lock.
    ThreadLock,
    /// Unlock.
    ThreadUnlock,
    /// Delete.
    ThreadDelete,
    /// The delete dialog.
    ThreadDeleteTitle,
    /// Its text.
    ThreadDeleteBody,
    /// Its button.
    ThreadDeleteConfirm,
    /// In place of the composer of a locked thread.
    ThreadComposerLocked,
    /// Above the composer of an archived thread.
    ThreadComposerArchived,
    /// In place of a deleted starter message.
    ThreadStarterDeleted,
    /// "The original message isn't available".
    ThreadStarterUnavailable,
    /// "Resize thread panel" (the handle on its left edge).
    ThreadResize,
    /// Why a thread change did not go through.
    ThreadEditForbidden,
    /// The thread is gone.
    ThreadEditGone,
    /// Anything else.
    ThreadEditFailed,
    /// A pin card's Unpin.
    PinsUnpin,
    /// A pinned message's Jump button.
    PinsJump,
    /// The thread panel's Follow button (UI-31).
    ThreadFollow,
    /// The same button while the viewer follows the thread.
    ThreadFollowing,
    /// The thread panel's close button.
    ThreadClose,
    /// A thread with one reply.
    ThreadReplyOne,
    /// A thread's reply count: "{n} replies".
    ThreadReplies,
    /// The starter chip's last reply: "last {when}".
    ThreadLast,
    /// The thread composer's placeholder.
    ThreadPlaceholder,
    /// After an edited message's text.
    MessageEdited,
    /// The line under a message that was not sent: "Not sent. {why}".
    SendNotSent,
    /// Not sent: slow mode.
    SendFailSlowMode,
    /// Not sent: too many at once.
    SendFailRateLimited,
    /// Not sent: no right to post here.
    SendFailForbidden,
    /// Not sent: a moderator's timeout runs.
    SendFailTimedOut,
    /// Not sent: the server's wait for new members runs.
    SendFailNewMember,
    /// Not sent: too many mentions.
    SendFailMentions,
    /// Not sent: refused for another reason.
    SendFailRejected,
    /// Not sent, as far as known: the server never answered.
    SendFailUnconfirmed,
    /// Not sent before the app closed.
    SendFailRecovered,
    /// Not sent, and too old to send again.
    SendFailExpired,
    /// "Upload failed".
    UploadFailed,
    /// "Upload cancelled".
    UploadCancelled,
    /// Sends the message again.
    SendRetry,
    /// The label beside a webhook's name.
    TagWebhook,
    /// Its tooltip.
    TagWebhookTitle,
    /// The label beside the name of an imported message's author.
    TagImported,
    /// Its tooltip.
    TagImportedTitle,
    /// Drops the message that was not sent.
    SendDelete,
    /// The label on the line above the first unread message (UI-51).
    NewLine,
    /// The unread bar: "{count} new messages since {time}".
    UnreadSince,
    /// The same, for one message: "1 new message since {time}".
    UnreadSinceOne,
    /// The unread bar with more than the server counts.
    UnreadMany,
    /// The unread bar's button.
    UnreadMarkRead,
    /// The line over a message box whose text is too long.
    ComposerTooLong,
    /// The same, by one character.
    ComposerTooLongOne,
    /// The message box ring's tooltip near the length limit.
    ComposerRoom,
    /// The message box ring's tooltip while slow mode counts down.
    ComposerSlowMode,
    /// The round button back to the newest message.
    ToNewest,
    /// The pill over old history.
    JumpToPresent,
    /// The message menu's Create Thread (UI-31).
    MenuCreateThread,
    /// The Create Thread dialog's title.
    ThreadCreateTitle,
    /// The dialog's name field label.
    ThreadNameLabel,
    /// The dialog's help line: whose message the thread starts from.
    ThreadCreateHint,
    /// The dialog's main button.
    ThreadCreateSubmit,
    /// The dialog with no usable name.
    ThreadNameRequired,
    /// Create refused: no right to start one here.
    ThreadCreateForbidden,
    /// Create refused: the message is gone.
    ThreadCreateGone,
    /// Create refused: too many.
    ThreadCreateRateLimited,
    /// Create refused: the name.
    ThreadCreateBadRequest,
    /// Create refused: the server timed out.
    ThreadCreateTimedOut,
    /// No answer came.
    ThreadCreateUnconfirmed,
    /// Not sent: offline.
    ThreadCreateOffline,
    /// Any other refusal.
    ThreadCreateFailed,
    /// The pins panel with no pins.
    PinsEmpty,
    /// The pins panel when the read failed.
    PinsLoadFailed,
    /// The hover bar's React button: "React".
    ActionReact,
    /// The menu's "Add Reaction", also the + chip's name.
    MenuAddReaction,
    /// The reaction picker's search placeholder.
    EmojiSearch,
    /// The reaction picker when nothing matches.
    EmojiEmpty,
    /// Picker category "Recent".
    EmojiRecent,
    /// Picker category "Smileys".
    EmojiSmileys,
    /// Picker category "People".
    EmojiPeople,
    /// Picker category "Nature".
    EmojiNature,
    /// Picker category "Food".
    EmojiFood,
    /// Picker category "Travel".
    EmojiTravel,
    /// Picker category "Activities".
    EmojiActivities,
    /// Picker category "Objects".
    EmojiObjects,
    /// Picker category "Symbols".
    EmojiSymbols,
    /// Picker category "Flags".
    EmojiFlags,
    /// "Server": the heading of the server's own emoji.
    EmojiServer,
    /// Who reacted: "{names} reacted with {emoji}".
    Reacted,
    /// Who reacted, past the names shown: "{names} and 1 other reacted with {emoji}".
    ReactedOthersOne,
    /// Who reacted, past the names shown: "{names} and {n} others reacted with {emoji}".
    ReactedOthers,
    /// The last two names of a list: "{rest} and {last}".
    ListAnd,
    /// The viewer among the names: "{name} (you)".
    ReactedYou,
    /// The who-reacted tooltip while the names load.
    ReactedLoading,
    /// Autocomplete heading: "Members matching @{query}".
    AcMembersMatching,
    /// Autocomplete heading for a bare `@`: "Members".
    AcMembers,
    /// Autocomplete heading: "Roles".
    AcRoles,
    /// Autocomplete heading: "Channels matching #{query}".
    AcChannelsMatching,
    /// Autocomplete heading for a bare `#`: "Channels".
    AcChannels,
    /// Autocomplete heading: "Emoji matching :{query}".
    AcEmojiMatching,
    /// The `@everyone` row's note.
    AcEveryone,
    /// The `@here` row's note.
    AcHere,
    /// A role row's note: "1 member".
    AcRoleMembersOne,
    /// A role row's note: "{n} members".
    AcRoleMembers,
    /// The autocomplete footer.
    AcHint,
    /// A channel row's type: "Text".
    KindText,
    /// A channel row's type: "Voice".
    KindVoice,
    /// A channel row's type: "Announcement".
    KindAnnouncement,
    /// A channel row's type: "Forum".
    KindForum,
    /// A pin row: "{author} pinned {message} to this channel. See all {pins}."
    PinRow,
    /// A pin row's "a message".
    PinRowMessage,
    /// A pin row's "pinned messages", which opens the pins panel.
    PinRowPins,
    /// The hover bar's Edit (own messages).
    ActionEdit,
    /// The message menu's Edit Message.
    MenuEdit,
    /// The edit field's label (UI-28).
    EditLabel,
    /// The edit hint: "escape to" before the cancel link.
    EditEscapeTo,
    /// The edit hint's cancel link.
    EditCancel,
    /// The edit hint's separator.
    EditSeparator,
    /// The edit hint: "enter to" before the save link.
    EditEnterTo,
    /// The edit hint's save link.
    EditSave,
    /// An edit over the length limit: "{max}".
    EditTooLong,
    /// Under the edit field: the server did not take the edit.
    EditFailed,
    /// Under the edit field: no answer to the edit came.
    EditUnconfirmed,
    /// The hover bar's Pin.
    ActionPin,
    /// The hover bar's Unpin.
    ActionUnpin,
    /// The hover bar's Delete.
    ActionDelete,
    /// The hover bar's More (opens the message menu).
    ActionMore,
    /// A quick reaction's tooltip.
    ActionReactWith,
    /// The message menu's Copy Message ID (developer mode).
    MenuCopyId,
    /// The message menu's Copy Text.
    MenuCopyText,
    /// Message menu: copies the selected part.
    MenuCopySelection,
    /// The emoji picker's skin tone button.
    EmojiSkinTone,
    /// A message box's emoji button.
    ComposerEmoji,
    /// Message menu: makes it and later messages unread again.
    MenuMarkUnread,
    /// Message menu: copies the message's link.
    MenuCopyMessageLink,
    /// The menu entry that copies the link under the pointer.
    MenuCopyWebLink,
    /// The menu entry that opens the link under the pointer.
    MenuOpenLink,
    /// The Delete key's name on a menu entry.
    MenuKeyDelete,
    /// The channel menu's heading, before the channel's name.
    MenuChannel,
    /// The channel menu's entry that reads the channel.
    MenuMarkRead,
    /// The channel menu's entry that pins the channel in the sidebar.
    MenuPinToTop,
    /// The channel menu's entry that takes it out of the pinned group.
    MenuUnpinFromTop,
    /// A channel pin the server did not take.
    ChannelPinFailed,
    /// A channel unpin the server did not take.
    ChannelUnpinFailed,
    /// The pin list is full, for a channel.
    ChannelPinFull,
    /// The sidebar's heading over the pinned channels.
    PinnedGroup,
    /// The channel menu's entry that opens the mute lengths.
    MenuMute,
    /// The channel menu's entry that ends a mute.
    MenuUnmute,
    /// A mute length: `{count}` minutes.
    MenuMuteMinutes,
    /// A mute length: one hour.
    MenuMuteHour,
    /// A mute length: `{count}` hours.
    MenuMuteHours,
    /// A mute without an end.
    MenuMuteForever,
    /// The channel menu's entry that opens its notification levels.
    MenuNotifySettings,
    /// The channel follows the server; `{level}` is what that gives.
    MenuNotifyDefault,
    /// The channel menu's entry that copies a link to it.
    MenuCopyLink,
    /// The category menu's entry that reads its channels.
    MenuMarkCategoryRead,
    /// The category menu's entry that unfolds it.
    MenuExpandCategory,
    /// The category menu's entry that folds it.
    MenuCollapseCategory,
    /// The category menu's entry that folds every category.
    MenuCollapseAll,
    /// The category menu's entry that unfolds every category.
    MenuExpandAll,
    /// The message menu's Pin Message.
    MenuPin,
    /// The message menu's Unpin Message.
    MenuUnpin,
    /// The message menu's Delete Message.
    MenuDelete,
    /// The delete dialog's title (UI-28).
    DeleteTitle,
    /// The delete dialog's text.
    DeleteBody,
    /// The delete dialog's tip.
    DeleteShiftTip,
    /// The reply bar above the composer (UI-26).
    ReplyingTo,
    /// The reply bar's ping toggle, on.
    ReplyPingOn,
    /// The reply bar's ping toggle, off.
    ReplyPingOff,
    /// The ping toggle's tooltip.
    ReplyPingLabel,
    /// The reply bar's close button.
    ReplyCancel,
    /// The message the delete dialog asks about: "{author}: {text}".
    DeletePreview,
    /// The composer's placeholder in a DM, "Message @{name}" (UI-12).
    ComposerPlaceholderDm,
    /// The composer's placeholder in a group, "Message {name}".
    ComposerPlaceholderGroup,
    /// Over the message box: the client has too much waiting to take more.
    ComposerBusy,
    /// Over the message box: its server is signed out.
    ComposerNoSession,
    /// Over the message box: the outbox is full.
    ComposerOutboxFull,
    /// Under the message box: the message was refused.
    ComposerNotSent,
    /// "Message {channel}": a voice channel's chat.
    ComposerPlaceholderVoice,
    /// The second line of a DM tab while someone types.
    DmTyping,
    /// The Direct panel with no conversation.
    DmEmpty,
    /// The Chats tab's search field.
    DmFind,
    /// The Chats tab when no conversation answers to the search.
    DmFindNone,
    /// The heading over the pinned conversations.
    DmPinned,
    /// The heading over the others.
    DmRecent,
    /// The tooltip of the mark on a conversation that has a tab.
    DmHasTab,
    /// The x on a group's row.
    DmLeaveShort,
    /// The DM menu's entry that pins a conversation.
    DmPin,
    /// The DM menu's entry that unpins it.
    DmUnpin,
    /// A pin the server did not take.
    DmPinFailed,
    /// An unpin the server did not take.
    DmUnpinFailed,
    /// The pin list is full.
    DmPinFull,
    /// The Direct panel's list heading.
    DmChats,
    /// The preview of a DM nobody wrote in.
    DmNoMessages,
    /// The tooltip of a DM tab's x.
    DmCloseTab,
    /// The popup button that moves a DM to the main pane.
    DmOpenMain,
    /// The popup button that folds it to its tab.
    DmMinimise,
    /// The "+N" menu entry that closes every hidden tab.
    DmCloseThese,
    /// The tooltip of the "+N" button.
    DmHiddenTabs,
    /// What an empty DM shows.
    DmStart,
    /// A DM's last line is under a minute old.
    DmAgoNow,
    /// A DM's last line is minutes old.
    DmAgoMinutes,
    /// A DM's last line is hours old.
    DmAgoHours,
    /// A DM's last line is days old.
    DmAgoDays,
    /// A DM's last line is months old.
    DmAgoMonths,
    /// A DM's last line is years old.
    DmAgoYears,
    /// The Direct panel's "People" tab.
    DmPeople,
    /// The "Online" chip of the People tab, "Online {count}".
    DmPeopleOnline,
    /// The "All" chip of the People tab, "All {count}".
    DmPeopleAll,
    /// The People tab's chip of those in a voice channel, "In voice {count}".
    DmPeopleVoice,
    /// The People tab's chip of those in a game, "Playing {count}".
    DmPeoplePlaying,
    /// Joins the voice channel the person of a People row is in.
    DmPeopleJoin,
    /// The People tab's search box.
    DmPeopleSearch,
    /// The People tab with nobody to list.
    DmPeopleEmpty,
    /// A person's "Message" button.
    DmMessage,
    /// The tooltip of the popup's resize handles.
    DmResize,
    /// The viewer's own name in a group row and the member panel: "You".
    GroupYou,
    /// A group row's person nobody knows: "Unknown user".
    GroupUnknownUser,
    /// "{author} added {target} to the group".
    GroupAdd,
    /// "{author} removed {target} from the group".
    GroupRemove,
    /// "{author} left the group".
    GroupLeave,
    /// "{author} changed the group name: {name}".
    GroupRename,
    /// "{author} removed the group name".
    GroupRenameCleared,
    /// "{author} changed the group icon".
    GroupIcon,
    /// "{author} removed the group icon".
    GroupIconRemoved,
    /// "{name} started a call".
    CallRowLive,
    /// "Join": the button on a running call's row.
    CallRowJoin,
    /// "{name} started a call that lasted a few seconds".
    CallRowSeconds,
    /// "{name} started a call that lasted 1 minute".
    CallRowMinute,
    /// "{name} started a call that lasted {count} minutes".
    CallRowMinutes,
    /// "You missed a call from {name} that lasted a few seconds".
    CallRowMissedSeconds,
    /// "You missed a call from {name} that lasted 1 minute".
    CallRowMissedMinute,
    /// "You missed a call from {name} that lasted {count} minutes".
    CallRowMissedMinutes,
    /// A welcome row's greetings, one per row by its id.
    Welcome0,
    /// The second greeting.
    Welcome1,
    /// The third greeting.
    Welcome2,
    /// The fourth greeting.
    Welcome3,
    /// The fifth greeting.
    Welcome4,
    /// A welcome row's button.
    Wave,
    /// The button once the viewer waved.
    Waved,
    /// History that could not be read.
    MessagesLoadFailed,
    /// Reads it again.
    MessagesRetry,
    /// Above a group's messages, "{n} members: {names}".
    DmHeadingMembers,
    /// The member panel's accessible name: "Group members".
    GroupPanelLabel,
    /// The member panel's heading, "Members: {count}".
    GroupMembersHeading,
    /// The member panel's "Add People" button.
    GroupAddPeople,
    /// The viewer's row in the member panel, "{name} (you)".
    GroupSelf,
    /// The crown's tooltip, "Group owner".
    GroupOwnerBadge,
    /// The tooltip of a member's "…" button, "Actions for {name}".
    GroupMoreActions,
    /// The owner's menu entry that removes a member.
    GroupRemoveMember,
    /// The owner's menu entry that hands the group on.
    GroupMakeOwner,
    /// The remove dialog's title, "Remove {name} from the group?".
    GroupRemoveTitle,
    /// The remove dialog's text.
    GroupRemoveBody,
    /// The remove dialog's confirm button.
    GroupRemoveConfirm,
    /// The hand-on dialog's title, "Make {name} the group owner?".
    GroupOwnerTitle,
    /// The hand-on dialog's text.
    GroupOwnerBody,
    /// The hand-on dialog's confirm button.
    GroupOwnerConfirm,
    /// A full group refused an add.
    GroupErrFull,
    /// An add the server refused.
    GroupErrCantAdd,
    /// An add of someone the server does not know.
    GroupErrCantAddMissing,
    /// A remove or hand-on the server refused.
    GroupErrNotOwner,
    /// A remove or hand-on of someone no longer in the group.
    GroupErrNotInGroup,
    /// A change refused because the viewer is timed out.
    GroupErrTimedOut,
    /// Any other failed group change.
    GroupErrGeneric,
    /// The DM menu's "Rename Group" and the rename dialog's title.
    DmRenameGroup,
    /// The rename dialog's line under its title.
    DmRenameHint,
    /// The rename field's placeholder.
    DmGroupNamePlaceholder,
    /// The rename dialog's line when the server did not take the name.
    DmRenameFailed,
    /// The rename dialog's save button.
    DmRenameSave,
    /// The hint under a one-line field, "Up to {max} characters, on one line.".
    LimitLineHint,
    /// A group name over the limit.
    LimitGroupNameTooLong,
    /// The DM menu's entry that leaves a group.
    DmLeaveGroup,
    /// The DM menu's entry that closes a 1:1 DM.
    DmCloseDm,
    /// The leave dialog's title.
    DmLeaveTitle,
    /// The leave dialog's text for a group nobody owns.
    DmLeaveBody,
    /// The leave dialog's text for a group with an owner.
    DmLeaveBodyRejoin,
    /// The notice when leaving or closing was refused.
    DmLeaveFailed,
    /// The member picker's title when adding to a group.
    PickerAddTitle,
    /// The member picker's line, "Select up to {max} more people to add to this group".
    PickerAddHint,
    /// The member picker's add button.
    PickerAdd,
    /// The member picker's search box.
    PickerSearch,
    /// The member picker with nobody to list.
    PickerNoMatches,
    /// The tooltip of a picked person's chip, "Remove {name}".
    PickerRemoveChip,
    /// The Direct panel's "+" button (tooltip): "New DM".
    DmNew,
    /// The new message picker's title.
    PickerTitle,
    /// The new message picker's line, "Select one member for a DM, or up to {max} for a group".
    PickerGroupHint,
    /// The new message picker's group name field, shown with two picks.
    PickerGroupNamePlaceholder,
    /// The new message picker's button with one pick.
    PickerCreate,
    /// The new message picker's button with two or more picks, "Create Group DM ({count})".
    PickerCreateGroup,
    /// A group the server would not create for these people.
    DmGroupRefused,
    /// Any other failure to create a group.
    DmCreateGroupFailed,
    /// The Direct panel's "Requests" tab (UI-12, D-136).
    DmRequestsTab,
    /// The Requests tab's first line.
    RequestsIntro,
    /// The Requests tab's second line: what the choices do.
    RequestsHelp,
    /// The Requests tab before the list was read.
    RequestsLoading,
    /// The Requests tab when the list could not be read.
    RequestsUnavailable,
    /// Reads the requests again.
    RequestsRetry,
    /// The Requests tab while the server is away.
    RequestsReconnecting,
    /// "Accepted {name}'s request. Opening your conversation…".
    RequestAccepted,
    /// "Ignored {name}'s request.".
    RequestIgnored,
    /// "Deleted {name}'s request.".
    RequestDeleted,
    /// "Blocked {name} and removed their request.".
    RequestBlocked,
    /// The Requests tab with no waiting request.
    RequestsEmpty,
    /// A request whose held message has no text.
    RequestNoText,
    /// A request whose sender has no name.
    RequestUnknownSender,
    /// A request's Accept button.
    RequestAccept,
    /// A request's Ignore button.
    RequestIgnore,
    /// A request's Delete button (it asks first).
    RequestDelete,
    /// A request's Block button (it asks first).
    RequestBlock,
    /// Accept while its answer is awaited.
    RequestAccepting,
    /// Ignore while its answer is awaited.
    RequestIgnoring,
    /// Delete while its answer is awaited.
    RequestDeleting,
    /// Block while its answer is awaited.
    RequestBlocking,
    /// A decision on a request that was handled elsewhere, "{name}".
    RequestStale,
    /// A decision that did not go through, "{name}".
    RequestFailed,
    /// The Delete confirm's title.
    RequestDeleteTitle,
    /// The Delete confirm's text, "{name}".
    RequestDeleteBody,
    /// The Delete confirm's button.
    RequestDeleteConfirm,
    /// The Block confirm's title, "{name}".
    RequestBlockTitle,
    /// The Block confirm's text, "{name}".
    RequestBlockBody,
    /// The Block confirm's button.
    RequestBlockConfirm,
    /// "Attach file".
    AttachFile,
    /// "File uploads not available".
    AttachUnavailable,
    /// "Uploads are disabled on this server".
    AttachServerDisabled,
    /// "You can't attach files in this channel".
    AttachNotAllowed,
    /// "Remove attachment {filename}".
    AttachRemove,
    /// "Mark as spoiler".
    AttachMarkSpoiler,
    /// "Dismiss".
    AttachDismiss,
    /// "Remove".
    AttachRemoveFile,
    /// "Add a message (Enter sends when uploads finish)".
    ComposerWithFiles,
    /// "Drop to upload to {target}".
    DropToUpload,
    /// "Up to {max} files, {limit} MB each on this server".
    DropLimits,
    /// "File too large: {filename} exceeds {limit} MB limit".
    UploadTooLarge,
    /// "{filename} can't be uploaded: this server doesn't allow .{ext} files".
    UploadTypeBlocked,
    /// "{filename} can't be uploaded: this server only accepts certain file types".
    UploadTypeNotAccepted,
    /// "You can attach at most {max} files to a message".
    UploadTooMany,
    /// "Upload failed: {detail}".
    UploadFailedDetail,
    /// "Some files weren't sent — send again to attach them, or remove them".
    UploadNotAttached,
    /// "Your storage is full — delete files or ask a server admin.".
    UploadQuotaFull,
    /// "The server is low on disk space — try again later.".
    UploadLowDisk,
    /// "The server could not store that. Try again.".
    UploadNotStored,
    /// "The upload took too long for this connection. Try a smaller file or a faster network.".
    UploadTimedOut,
    /// "The server is temporarily unavailable. Try again.".
    UploadServerUnavailable,
    /// "Your session has expired — sign in again.".
    UploadSessionExpired,
    /// "Connection problem".
    UploadNoConnection,
    /// "The file could not be read.".
    UploadUnreadable,
    /// "Cancel upload".
    UploadCancel,
    /// "Retry".
    UploadRetry,
    /// "Uploading 1 file".
    UploadingOne,
    /// "Uploading {count} files".
    UploadingMany,
}

fn english(key: Key) -> &'static str {
    match key {
        Key::SignInTitle => "Sign in",
        Key::SignInSubtitle => "Connect to your server",
        Key::HostLabel => "Server Address",
        Key::HostPlaceholder => "e.g. chat.example.com:8443",
        Key::UsernameLabel => "Username",
        Key::PasswordLabel => "Password",
        Key::SigningIn => "Signing in…",
        Key::SigningOut => "Signing out…",
        Key::TotpTitle => "Two-Factor Authentication",
        Key::TotpDescription => {
            "Enter the 6-digit code from your authenticator app, or an emergency recovery code."
        }
        Key::TotpLabel => "Authentication or recovery code",
        Key::TotpPlaceholder => "000000 or XXXXX-XXXXX",
        Key::TotpVerify => "Verify",
        Key::TotpVerifying => "Verifying…",
        Key::TotpFailed => "Verification failed.",
        Key::Cancel => "Cancel",
        Key::EditProfile => "Edit profile",
        Key::ProfileHeading => "Profile",
        Key::ProfileDisplayName => "Display name",
        Key::ProfileDisplayNamePlaceholder => "Shown instead of your username",
        Key::ProfileAbout => "About me",
        Key::ProfileAboutPlaceholder => "A little about you",
        Key::ProfileBannerColour => "Banner colour",
        Key::ProfileBannerNone => "No colour",
        Key::ProfileSave => "Save profile",
        Key::ProfileSaving => "Saving...",
        Key::ProfileSaved => "Profile saved.",
        Key::ProfileSaveFailed => "Failed to save profile.",
        Key::ProfileTimedOut => "You can't change your display name while you are timed out.",
        Key::ProfileRateLimited => "Too many changes. Try again in a minute.",
        Key::ProfileRejected => {
            "The server did not accept this profile. Check the fields and try again."
        }
        Key::ProfileUnavailable => "Your profile can't be saved until the connection is back.",
        Key::ProfileNameTooLong => "A display name can be at most 32 characters.",
        Key::ProfileNameBadChars => "This display name has characters that aren't allowed.",
        Key::ProfileAboutTooLong => "About me can be at most 300 characters.",
        Key::ProfileCounter => "{count} / {max}",
        Key::ProfileHandle => "@{username}",
        Key::ProfileLeaveHint => "Leaving with unsaved changes asks first",
        Key::UnsavedTitle => "Unsaved changes",
        Key::UnsavedBody => "Your profile has changes that are not saved yet.",
        Key::KeepEditing => "Keep editing",
        Key::Discard => "Discard",
        Key::CertFirstUseTitle => "New Server Certificate",
        Key::CertFirstUseHeading => "Confirm the certificate fingerprint",
        Key::CertFirstUseDescription => {
            "This is the first connection to this server, so its certificate is not yet trusted. Verify the fingerprint below out-of-band (e.g. with the server operator) before trusting it — on an untrusted network an attacker could present a fake certificate."
        }
        Key::CertFingerprint => "Fingerprint",
        Key::CertFirstUseAccept => "Trust This Certificate",
        Key::CertMismatchHeading => "Certificate Changed",
        Key::CertMismatchDescription => {
            "This server is presenting a different certificate from the one you trusted before. Verify the fingerprint with the server owner through another channel before accepting, and accept only if it matches Current below, character for character. If it does not match, or you cannot check, choose Disconnect."
        }
        Key::CertPrevious => "Previous",
        Key::CertCurrent => "Current",
        Key::CertMismatchAccept => "Accept New Certificate",
        Key::CertReject => "Disconnect",
        Key::CertHost => "Host",
        Key::CertNotAccepted => {
            "The certificate was not accepted, so the server stays disconnected."
        }
        Key::ErrorInvalidCredentials => "Incorrect username or password.",
        Key::ErrorUnreachable => "Server unreachable",
        Key::ErrorServer => "Server error",
        Key::ErrorSessionFailed => "Could not start your session. Try signing in again.",
        Key::ErrorSavedPasswordGone => "The saved password no longer works. Type your password.",
        Key::ErrorSignInAgain => "Type your password to sign in again.",
        Key::ServerNeedsAppUpdate => "App update needed",
        Key::ServerNeedsServerUpdate => "Server update needed",
        Key::SignedOut => "Signed out",
        Key::EndedBannedTitle => "You have been banned from {server}",
        Key::EndedBannedBody => {
            "The server closed your session. Your other servers are not affected."
        }
        Key::EndedAppealLabel => "To appeal:",
        Key::EndedAppealBody => "contact the person who runs this server.",
        Key::EndedElsewhereTitle => "Signed in elsewhere",
        Key::EndedElsewhereBody => "This sign-in is in use in another window or app.",
        Key::EndedSignedOutTitle => "You were signed out",
        Key::EndedSignedOutBody => "Your session on {server} ended. Sign in again to go back.",
        Key::EndedAppTooOldTitle => "Update this app to connect",
        Key::EndedAppTooOldBody => "{server} runs a newer version of OwnCord than this app.",
        Key::EndedServerTooOldTitle => "This server is too old",
        Key::EndedServerTooOldBody => {
            "{server} runs an older version of OwnCord than this app. Ask the server owner to update it."
        }
        Key::EndedIncompatibleTitle => "Different versions",
        Key::EndedIncompatibleBody => {
            "{server} runs a different version of OwnCord, so this app can't connect."
        }
        Key::EndedNoAnswerTitle => "The server did not answer",
        Key::EndedNoAnswerBody => "{server} did not finish the sign-in in time.",
        Key::EndedCloseTab => "Close tab",
        Key::EndedRemoveServer => "Remove server",
        Key::EndedUseHere => "Use here",
        Key::EndedSignInAgain => "Sign in again",
        Key::EndedTryAgain => "Try again",
        Key::ErrorKeychain => {
            "The system keyring did not answer. Unlock it and try again, or type your password."
        }
        Key::ErrorRateLimited => "Too many requests. Try again later.",
        Key::ComposerPlaceholder => "Message #{channel}",
        Key::DateToday => "Today at {time}",
        Key::DateYesterday => "Yesterday at {time}",
        Key::OfflineRetryIn => "Connection lost. Retrying in {seconds} s",
        Key::OfflineReconnecting => "Connection lost. Reconnecting…",
        Key::OfflineRestart => "The server is restarting. Retrying in {seconds} s",
        Key::RestartIn => "Server restarting in {seconds} seconds…",
        Key::RestartNow => "Server restarting…",
        Key::OfflineBusy => "The server is busy. Reconnecting soon",
        Key::OfflineUnreadable => {
            "This version of OwnCord cannot read what the server sent. Trying again in {seconds} s"
        }
        Key::OfflineRetryNow => "Retry now",
        Key::ComposerOffline => "Message waits until you are back online",
        Key::PostTimedOut => "You can't send messages until {time}",
        Key::PostNewMember => "New members can post in {time}",
        Key::PostVoiceChatOff => "Text chat is turned off in this voice channel",
        Key::PostAnnouncementOnly => "Only moderators can post in announcement channels",
        Key::PostNotAllowed => "You don't have permission to send messages here",
        Key::ChannelWelcome => "Welcome to #{channel}",
        Key::ChannelWelcomeHint => "This is the start of the channel. Say hi!",
        Key::DayToday => "Today",
        Key::DayYesterday => "Yesterday",
        Key::VoiceCategory => "Voice",
        Key::SearchJumpPlaceholder => "Jump to a channel or server (Ctrl+K)",
        Key::SearchJumpTo => "Jump to",
        Key::ChannelsMenu => "Channels",
        Key::SearchNoResults => "No matches",
        Key::SearchMessagesPlaceholder => "Search messages (Ctrl+F)",
        Key::SearchResultsTitle => "Search results",
        Key::SearchScopeServer => "Whole server",
        Key::SearchScopeChannel => "in #{channel}",
        Key::SearchScopeDm => "in {name}",
        Key::SearchSortNewest => "Newest",
        Key::SearchSortBest => "Best",
        Key::SearchRemoveFilter => "Remove filter",
        Key::SearchCountOne => "1 result",
        Key::SearchCount => "{count} results",
        Key::SearchCountMore => "{count}+ results",
        Key::SearchGroupHeader => "# {name} \u{b7} {count}",
        Key::SearchInThread => "in thread {name}",
        Key::BlockedMessage => "Blocked message",
        Key::SearchLoadMore => "Load more",
        Key::SearchNone => "No results found",
        Key::SearchNoneHint => "Try fewer words or remove a filter.",
        Key::SearchFailed => "Search failed",
        Key::SearchRetry => "Retry",
        Key::SearchRateLimited => "Too many searches. Try again in a moment.",
        Key::SearchTooBroad => {
            "Showing the best {count} matches. Add words or a filter to narrow it down."
        }
        Key::SearchBadFilter => "That filter isn't valid yet. Finish or remove it.",
        Key::SearchMoreFailed => "Could not load more results.",
        Key::SuggestMembers => "{key}: members",
        Key::SuggestMembersMatching => "{key}: members matching \"{query}\"",
        Key::SuggestChannels => "{key}: channels",
        Key::SuggestChannelsMatching => "{key}: channels matching \"{query}\"",
        Key::SuggestValues => "{key}: one of",
        Key::SuggestDate => "{key}: a date, year-month-day",
        Key::SuggestAddFilter => "Add a filter",
        Key::SuggestHintMember => "a member",
        Key::SuggestHintChannel => "a channel",
        Key::SuggestHintHas => "link, image, file, video, sound",
        Key::SuggestHintDate => "a date, like 2026-03-14",
        Key::SuggestHintPinned => "true or false",
        Key::SuggestKeys => "Tab completes \u{b7} Enter searches",
        Key::MemberListToggle => "Member List",
        Key::Direct => "Direct",
        Key::CallAccept => "Accept",
        Key::CallDecline => "Decline",
        Key::CallIsCallingYou => "is calling you · {seconds} s",
        Key::CallGroupIsCalling => "{name} is calling · {seconds} s",
        Key::CallCalling => "Calling {name}…",
        Key::CallCallingShort => "Calling…",
        Key::CallRingingHint => "Ringing stops after 30 seconds.",
        Key::CallDeclined => "{name} declined the call",
        Key::CallDeclinedShort => "{name} declined",
        Key::CallNoAnswer => "{name} didn't answer",
        Key::CallNoAnswerShort => "No answer",
        Key::CallPeerOffline => "{name} is offline",
        Key::CallNotRung => "Your call did not go out",
        Key::CallStillIn => "You're still in the call, so {name} can join later.",
        Key::CallRingAgain => "Ring again",
        Key::CallNotIn => "Not in call",
        Key::CallPeerLeft => "{name} left the call",
        Key::CallIsCalling => "{name} is calling…",
        Key::CallVoiceCall => "Voice call",
        Key::CallAcceptLong => "Accept call",
        Key::CallDeclineLong => "Decline call",
        Key::CallLiveOne => "{name} is in a call",
        Key::CallLiveMany => "{count} people are in a call",
        Key::CallJoinHint => "Join to talk.",
        Key::CallSwitchHint => "Joining leaves {channel}.",
        Key::CallJoin => "Join call",
        Key::CallSwitch => "Switch to this call",
        Key::CallSpeaking => "{name} is speaking",
        Key::CallLeave => "Leave call",
        Key::CallFold => "Collapse",
        Key::CallUnfold => "Expand",
        Key::CallYou => "You",
        Key::CallResize => "Resize call",
        Key::CallStart => "Call",
        Key::CallRunning => "In this call",
        Key::KeybindsAcceptCall => "Accept incoming call",
        Key::KeybindsDeclineCall => "Decline incoming call",
        Key::KeybindsCallNote => "While a call rings and OwnCord is in front.",
        Key::Connected => "Connected",
        Key::Connecting => "Connecting…",
        Key::Reconnecting => "Reconnecting…",
        Key::Offline => "Offline",
        Key::Online => "Online",
        Key::HostRequired => "Server address is required.",
        Key::HostInvalid => {
            "That is not a server address. Use a name or IP address with an optional port, like chat.example.com:8443."
        }
        Key::UsernameRequired => "Username is required.",
        Key::PasswordRequired => "Password is required.",
        Key::RegisterLink => "Need an account? Register",
        Key::RegisterTitle => "Create an account",
        Key::RegisterSubmit => "Register",
        Key::Registering => "Registering…",
        Key::InviteCodeLabel => "Invite Code",
        Key::InviteRequired => "Invite code is required for registration.",
        Key::UsernameHint => {
            "{min}–{max} characters: letters, digits, _ . and -. Start with a letter or digit."
        }
        Key::UsernameLength => "Username must be {min}–{max} characters.",
        Key::UsernameReserved => "Username is reserved.",
        Key::UsernameInvisible => "Username must not contain invisible characters.",
        Key::UsernameStart => "Username must start with a letter or digit.",
        Key::UsernameChars => "Username may only contain letters, digits, '_', '.' and '-'.",
        Key::UsernameMarkPlacement => {
            "Username has a combining mark that does not follow a letter."
        }
        Key::UsernameMarkStack => "Username must not stack more than {max} combining marks.",
        Key::PasswordTooShort => "Password must be at least {min} characters.",
        Key::PasswordHint => "At least {min} characters.",
        Key::RegistrationClosed => "Registration closed",
        Key::RegistrationClosedNotice => "Registration is closed on this server.",
        Key::RegistrationApprovalNotice => {
            "Registration requires admin approval. You can register now, but an admin must approve your account before you can sign in."
        }
        Key::RegistrationReceived => {
            "Registration received. An admin has to approve your account before you can sign in."
        }
        Key::RetentionKept => {
            "By default this server keeps messages until they are deleted; attachments are removed with their messages."
        }
        Key::RetentionHeading => "Message retention",
        Key::RetentionDay => {
            "By default this server deletes messages after 1 day; attachments are removed with their messages."
        }
        Key::RetentionDays => {
            "By default this server deletes messages after {days} days; attachments are removed with their messages."
        }
        Key::RecoverLink => "Lost your password or 2FA device? Recover your account",
        Key::RecoverTitle => "Account recovery",
        Key::RecoverDescription => {
            "Sign back in without your password or two-factor device. This sets a new password and signs out every other device."
        }
        Key::RecoverSecretLabel => {
            "Recovery kit secret, or a recovery credential from your server owner"
        }
        Key::RecoverSecretPlaceholder => "Secret or credential",
        Key::RecoverPasswordLabel => "New password",
        Key::RecoverSubmit => "Recover account",
        Key::Recovering => "Recovering…",
        Key::RecoverSecretRequired => "Enter your recovery kit secret or recovery credential.",
        Key::RecoverFailed => "Recovery failed.",
        Key::ServerBusyRetrying => "Server busy, retrying…",
        Key::ErrorAuthBusy => "The server is busy right now. Try again in a moment.",
        Key::ErrorBanned => "Your account has been suspended.",
        Key::ErrorBannedAppeal => "To appeal, contact the server owner: {contact}",
        Key::ErrorAccountLocked => {
            "Your account is temporarily locked after too many failed sign-in attempts. Try again later."
        }
        Key::ErrorRecoveryLocked => {
            "Account recovery is temporarily locked after too many failed attempts. Try again later."
        }
        Key::ErrorTooManyAttempts => "Too many failed attempts. Try again later.",
        Key::ErrorRegistrationQueueFull => {
            "This server is not accepting new applications right now. Try again later."
        }
        Key::ErrorRegistrationRateLimited => {
            "Too many accounts have been created from this network. Try again later."
        }
        Key::ErrorRegistrationFailed => "Registration failed. Please try again.",
        Key::ErrorRegistrationPaused => {
            "This server isn't taking new members right now. Try again later."
        }
        Key::ErrorRegisteredSignInFailed => {
            "Your account was created, but signing in failed. Sign in to continue."
        }
        Key::ErrorRecoveredSignInFailed => {
            "Your new password is set, but signing in failed. Sign in with the new password."
        }
        Key::ErrorRegisterUnconfirmed => {
            "The server's answer did not arrive, so it is not sure that your account was created. Try signing in. If that fails, register again."
        }
        Key::ErrorRecoverUnconfirmed => {
            "The server's answer did not arrive, so it is not sure that your new password is set. Try signing in with it. If that fails, recover again."
        }
        Key::TotpInvalidCode => "Enter a 6-digit code or an 11-character recovery code.",
        Key::MembersHeading => "MEMBERS",
        Key::MembersRoleGroup => "{role} \u{2014} {count}",
        Key::MembersOnlineGroup => "ONLINE \u{2014} {count}",
        Key::MembersOfflineGroup => "OFFLINE \u{2014} {count}",
        Key::CountOver99 => "99+",
        Key::ServerOnline => "{count} online",
        Key::ServerLatency => "{ms} ms",
        Key::ServerUnreachable => "Unreachable",
        Key::ServerDegraded => "Having problems",
        Key::RememberPassword => "Remember password",
        Key::AutoConnect => "Auto connect",
        Key::PasswordSaved => "Leave empty to use the saved password",
        Key::ServersAutoLogin => "Auto-login",
        Key::ServersAutoLoginOn => "Sign in at launch",
        Key::ServersAutoLoginOff => "Don't sign in at launch",
        Key::StatusIdle => "Idle",
        Key::StatusDnd => "Do Not Disturb",
        Key::StatusInvisible => "Invisible",
        Key::StatusHeading => "Status",
        Key::StatusShowMeAs => "Show me as",
        Key::StatusShowMeAsNote => "Do Not Disturb also silences desktop notifications",
        Key::StatusDndNote => "You will not receive desktop notifications",
        Key::StatusInvisibleNote => "You will appear offline",
        Key::StatusCustomPlaceholder => "Set a custom status",
        Key::StatusClearCustom => "Clear custom status",
        Key::StatusChange => "Change status",
        Key::CopyUserId => "Copy User ID",
        Key::LogOut => "Log out",
        Key::LogOutBody => "Are you sure you want to log out of {server}?",
        Key::LogOutForgets => {
            "This also forgets the saved password and turns off Auto connect for this account on this PC."
        }
        Key::MembersEmpty => "No members online",
        Key::MemberPlaying => "Playing {game}",
        Key::MemberListening => "Listening to {song}",
        Key::MemberInVoice => "In a voice channel",
        Key::ModeratorHeading => "MODERATION",
        Key::ModeratorMute => "Server mute",
        Key::ModeratorUnmute => "Server unmute",
        Key::ModeratorDeafen => "Server deafen",
        Key::ModeratorUndeafen => "Server undeafen",
        Key::ModeratorMoveTo => "Move to",
        Key::ModeratorDisconnect => "Disconnect",
        Key::ModeratorReconnecting => "Reconnecting. These work again once you are connected.",
        Key::ModeratorNotConnected => "Not connected. These need a connection to the server.",
        Key::RoomAfkHint => "AFK channel: people who are idle are moved here and can only listen",
        Key::RoomStatusSet => "Set a channel status",
        Key::RoomStatusSetTip => "Set a status everyone sees under this channel",
        Key::RoomStatusBy => "{text} (set by {name})",
        Key::RoomStatusPlaceholder => "Channel status",
        Key::RoomStatusHint => "Enter to save, Esc to cancel. Leave it empty to clear.",
        Key::TypingOne => "{name} is typing...",
        Key::TypingTwo => "{first} and {second} are typing...",
        Key::TypingThree => "{first}, {second}, and {third} are typing...",
        Key::TypingMany => "Several people are typing...",
        Key::TypingSomeone => "Someone",
        Key::Mute => "Mute",
        Key::Deafen => "Deafen",
        Key::AppearancePreview => "Preview",
        Key::AppearanceSampleOne => "Anyone up for a game night later?",
        Key::AppearanceSampleTwo => "Yes! Details on https://games.example/friday",
        Key::AppearanceSampleThree => "I will bring the snacks.",
        Key::AppearanceAccent => "Accent colour",
        Key::AppearanceAccentDesc => {
            "Where a colour would be hard to read, text and focus outlines keep the theme's own."
        }
        Key::AppearanceAccentTheme => "The theme's own colour",
        Key::SettingsSearchClear => "Clear search",
        Key::ColorMix => "Mix a colour",
        Key::ColorHue => "Hue",
        Key::ColorSaturation => "Saturation",
        Key::ColorLightness => "Lightness",
        Key::AppearanceAccentHex => "Theme colour",
        Key::AppearanceTextSize => "Text & size",
        Key::AppearanceFontSize => "Font size",
        Key::AppearanceZoom => "Zoom level",
        Key::AppearanceZoomDesc => "Makes everything in the window larger or smaller",
        Key::AppearanceZoomReset => "Reset",
        Key::AppearanceDensity => "Chat density",
        Key::AppearanceDensityDesc => "Log puts the time, name and message on one line",
        Key::AppearanceTime => "Date & time",
        Key::AppearanceClock => "Time format",
        Key::AppearanceClockDesc => "Choose 12-hour or 24-hour clocks for timestamps",
        Key::AppearanceClock12 => "12-hour",
        Key::AppearanceClock24 => "24-hour",
        Key::AppearanceDate => "Date format",
        Key::AppearanceDateDesc => "Auto follows your region",
        Key::AppearanceDateMdy => "MM/DD/YYYY",
        Key::AppearanceDateDmy => "DD/MM/YYYY",
        Key::AppearanceDateYmd => "YYYY-MM-DD",
        Key::AppearanceAuto => "Auto",
        Key::AppearanceCosy => "Cosy",
        Key::AppearanceCompact => "Compact",
        Key::AppearanceLog => "Log",
        Key::AccessTextSize => "Text size",
        Key::AccessTextSizeDesc => "Set in Appearance",
        Key::SettingPixels => "{value} px",
        Key::AccessMotion => "Motion",
        Key::AccessReadability => "Readability",
        Key::AccessColours => "Colours",
        Key::AccessChat => "Chat",
        Key::ImagesMedia => "Links & media",
        Key::ImagesLinkPreview => "Link preview",
        Key::ImagesLinkPreviewDesc => {
            "Shows a card for websites shared in chat. A server that builds these cards fetches each link once, so your computer does not contact the site"
        }
        Key::ImagesEmbeds => "Show embeds",
        Key::ImagesEmbedsDesc => "Shows a video card for YouTube links",
        Key::ImagesInline => "Inline attachment preview",
        Key::ImagesInlineDesc => "Shows linked pictures and GIFs in the chat",
        Key::ImagesAnimate => "Animate GIFs",
        Key::ImagesAnimateDesc => {
            "Plays GIFs and stickers while they are on screen. When off, they play while you point at them"
        }
        Key::ImagesReset => "Reset external content consent",
        Key::ImagesResetDesc => {
            "Asks again before your computer loads link previews and pictures from other sites"
        }
        Key::ImagesResetButton => "Reset",
        Key::ImagesResetDone => "Done. Content from other sites asks again.",
        Key::AccessReduceMotion => "Reduce motion",
        Key::AccessReduceMotionDesc => "Turns animations and transitions off",
        Key::AccessSyncMotion => "Sync with the system",
        Key::AccessSyncMotionAsking => {
            "Follow your system setting. It is asking for less motion right now."
        }
        Key::AccessSyncMotionNotAsking => {
            "Follow your system setting. It is not asking for less motion right now."
        }
        Key::AccessSyncMotionOff => "Follow your system setting when it asks for less motion.",
        Key::AccessHighContrast => "High contrast",
        Key::AccessHighContrastDesc => "Stronger text colours for better readability",
        Key::AccessLargeFont => "Large font",
        Key::AccessLargeFontDesc => "Larger text throughout the app",
        Key::AccessUnderline => "Always underline links",
        Key::AccessUnderlineDesc => "Underlines links in messages",
        Key::AccessSaturation => "Saturation",
        Key::AccessSaturationDesc => {
            "How vivid coloured names and the main buttons are. Pictures and video do not change."
        }
        Key::AccessRoleColours => "Role colours",
        Key::AccessRoleColoursDesc => "Shows names in the colour of their role",
        Key::SettingPercent => "{value} %",
        Key::PushToTalk => "Push to Talk",
        Key::Settings => "Settings",
        Key::SettingsCrumbUser => "User",
        Key::SettingsCrumbApp => "App",
        Key::SettingsUserHeading => "User settings",
        Key::SettingsAppHeading => "App settings",
        Key::SettingsSearch => "Search settings",
        Key::SettingsNoMatch => "No settings match",
        Key::SettingsClose => "Close settings",
        Key::SettingsVersion => "Version {version}",
        Key::TabAccount => "Account",
        Key::TabPrivacySafety => "Privacy & safety",
        Key::TabMyUploads => "My uploads",
        Key::UploadsHeading => "Your files",
        Key::UploadsIntro => {
            "Files you've uploaded across all channels and DMs. Remove one to free up space."
        }
        Key::UploadsUsed => "{used} used of {quota}",
        Key::UploadsUsedNoLimit => "{used} used, no limit",
        Key::UploadsNewest => "Newest",
        Key::UploadsLargest => "Largest",
        Key::UploadsSearch => "Search file names",
        Key::UploadsLoading => "Loading your uploads…",
        Key::UploadsLoadFailed => "Couldn't load your uploads.",
        Key::UploadsRetry => "Retry",
        Key::UploadsLoadMore => "Load more",
        Key::UploadsEmpty => "You haven't uploaded any files yet.",
        Key::UploadsNoMatch => "No uploads match your search.",
        Key::StartFailedTitle => "OwnCord failed to start",
        Key::StartFailedLog => "The log is in {path}",
        Key::StartBusy => {
            "OwnCord is already running but does not answer. Wait a moment, or end it and start it again."
        }
        Key::StartNoWindow => {
            "OwnCord could not open its window. Updating the graphics driver often helps."
        }
        Key::StartNoDisplay => "OwnCord needs a desktop to run on. No display was found.",
        Key::DiagTitle => "Connection test",
        Key::DiagIntro => {
            "Checks this client's connection. To check incoming voice, join a call with someone speaking before you start. The test does not join a call or send microphone audio."
        }
        Key::DiagMicrophone => "Include a brief microphone check",
        Key::DiagStart => "Start connection test",
        Key::DiagAgain => "Run again",
        Key::DiagCancel => "Cancel test",
        Key::DiagTesting => "Testing…",
        Key::DiagCancelled => "Test cancelled.",
        Key::DiagUnfinished => "The test could not finish. Try again.",
        Key::DiagServerChanged => "You changed to another server. Run a new test for this one.",
        Key::DiagAllWell => "Test complete. Everything tested is working.",
        Key::DiagProblemOne => "Test complete. 1 problem found.",
        Key::DiagProblems => "Test complete. {count} problems found.",
        Key::DiagNothing => "Test complete. Nothing could be tested yet.",
        Key::DiagCountPassed => "{count} passed",
        Key::DiagCountFailed => "{count} failed",
        Key::DiagCountNotTested => "{count} not tested",
        Key::DiagStepLine => "{step}: {status}. {detail}",
        Key::DiagPassed => "Passed",
        Key::DiagRunning => "Running",
        Key::DiagFailed => "Failed",
        Key::DiagNotTested => "Not tested",
        Key::DiagLimits => "What this test does not check",
        Key::DiagLimitsText => {
            "Results describe this device and this moment. The incoming voice check does not verify your speakers, what others hear from you or anyone's encryption identity. Other networks may behave differently."
        }
        Key::DiagStepServer => "Server",
        Key::DiagStepSignIn => "Sign-in",
        Key::DiagStepMessages => "Messages",
        Key::DiagStepMicrophone => "Microphone",
        Key::DiagStepVoice => "Voice",
        Key::DiagStepMedia => "Media",
        Key::DiagChecking => "Checking…",
        Key::DiagListening => {
            "Listening for sound from the call for a few seconds. Ask someone in it to speak."
        }
        Key::DiagServerReached => {
            "This client reached the server through its normal certificate-checked connection."
        }
        Key::DiagNoServer => "Choose and connect to a server, then run this test again.",
        Key::DiagServerTimeout => {
            "The server did not respond in time. Check your connection and server address, then retry."
        }
        Key::DiagServerRefused => {
            "The server could not be reached through the normal certificate-checked connection. Check the server address and any certificate prompt, then retry."
        }
        Key::DiagSignInAccepted => {
            "The server accepted a fresh request for your signed-in account."
        }
        Key::DiagSignInRefused => {
            "The account request failed. Reconnect or sign in again, then retry."
        }
        Key::DiagSignInFirst => "Sign in, then run this test again.",
        Key::DiagMessagesAnswered => "A fresh reply arrived on your live message connection.",
        Key::DiagMessagesSilent => {
            "No reply arrived on the live message connection. Wait until it reconnects, or check whether your network allows WebSocket connections."
        }
        Key::DiagMicrophoneHeard => {
            "Your microphone opened and reported audio. Nothing was recorded or sent."
        }
        Key::DiagMicrophoneDefaultHeard => {
            "Your saved microphone is not connected, so calls will use the system default. The default opened and reported audio; nothing was recorded or sent."
        }
        Key::DiagMicrophoneSilent => {
            "The microphone opened but no audio arrived. Check that it is not muted at the system level, or pick another microphone in Voice & video settings."
        }
        Key::DiagMicrophoneMissing => {
            "No input device was found. Plug one in and run the test again."
        }
        Key::DiagMicrophoneFailed => {
            "The microphone could not open. Allow it in your system's privacy settings, check Voice & video settings and reconnect your device."
        }
        Key::DiagMicrophoneTimeout => {
            "The microphone did not open in time. Reconnect it, then retry."
        }
        Key::DiagMicrophoneInCall => {
            "You are in a call that already uses your microphone, so it was not opened again."
        }
        Key::DiagMicrophoneSkipped => "The microphone check was not selected.",
        Key::DiagVoiceConnected => "Your current call is connected.",
        Key::DiagVoiceDisconnected => {
            "Your current call is not connected. Wait until it recovers, or leave and join the channel again."
        }
        Key::DiagVoiceNoCall => "Join a voice channel yourself, then run this test again.",
        Key::DiagMediaHeard => {
            "Sound from the call arrived during this check. This does not test your speakers, what you send, or the other person's identity."
        }
        Key::DiagMediaQuiet => {
            "No sound arrived from the call. Ask someone in it to speak and retry. If they already are, check voice permissions, encryption warnings and your network."
        }
        Key::DiagMediaCallChanged => {
            "The call changed during the check. Run it again in your current call."
        }
        Key::DiagMediaNoCall => "Join a call with another person speaking to test incoming sound.",
        Key::DiagMediaNoVoice => {
            "The voice connection has to work before incoming sound can be checked."
        }
        Key::HelpTitle => "Get help",
        Key::HelpCopy => "Copy diagnostics",
        Key::HelpFolder => "Open log folder",
        Key::HelpNote => {
            "Nothing is sent anywhere. Copy or open the files and share them yourself. Read them first: a log line can name your server."
        }
        Key::HelpFolderFailed => "The log folder could not be opened.",
        Key::HelpCopied => "Copied!",
        Key::EventLogLabel => "Keep a diagnostic event log",
        Key::EventLogDesc => {
            "Records what calls, devices and the server connection did, without names, messages or addresses. It stays on this device and is part of Copy diagnostics. Turning it off deletes it."
        }
        Key::LogsTechnical => "Technical details",
        Key::LogsClient => "Client logs",
        Key::LogsEntries => "{count} entries",
        Key::LogsEntriesOne => "1 entry",
        Key::LogsWarnings => "{count} warnings",
        Key::LogsWarningsOne => "1 warning",
        Key::LogsErrors => "{count} errors",
        Key::LogsErrorsOne => "1 error",
        Key::LogsShow => "Show",
        Key::LogsAll => "All",
        Key::LogsDebug => "Debug",
        Key::LogsInfo => "Info",
        Key::LogsWarn => "Warnings",
        Key::LogsError => "Errors",
        Key::LogsLevel => "Record from",
        Key::LogsCopyAll => "Copy all",
        Key::LogsClear => "Clear",
        Key::LogsEmpty => "No log entries.",
        Key::LogsVoice => "Voice engine state",
        Key::UploadsInDm => "DM with {name}",
        Key::UploadsNoChannel => "Unavailable channel",
        Key::UploadsPending => "Not sent",
        Key::UploadsAvatar => "Profile picture",
        Key::UploadsBanner => "Profile banner",
        Key::UploadsGroupIcon => "Group icon",
        Key::UploadsDeleted => "Deleted message",
        Key::UploadsRemove => "Remove",
        Key::UploadsRemoving => "Removing…",
        Key::UploadsRemoveTitle => "Remove this file?",
        Key::UploadsRemoveBody => {
            "{name} will be deleted for good and its {size} freed. If it was sent in a message, it disappears from that message for everyone."
        }
        Key::UploadsRemoveFailed => "Couldn't remove the file. Try again.",
        Key::UploadsInUse => {
            "This file is in use as a profile picture, banner or group icon. Change that first."
        }
        Key::TabAppearance => "Appearance",
        Key::TabAccessibility => "Accessibility",
        Key::TabVoiceVideo => "Voice & video",
        Key::TabTextImages => "Text & images",
        Key::TabNotifications => "Notifications",
        Key::TabKeybinds => "Keybinds",
        Key::TabStreamerMode => "Streamer mode",
        Key::TabAdvanced => "Advanced",
        Key::TabLogs => "Diagnostics & logs",
        Key::TabAbout => "About",
        Key::SettingsDevices => "Devices",
        Key::SettingsTheme => "Theme",
        Key::SettingsNotificationsHeading => "Alerts",
        Key::SettingsLevel => "Notification level",
        Key::SettingsLevelDesc => "Which messages alert you",
        Key::SettingsServerLevel => "Level for {server}",
        Key::SettingsServerLevelDesc => "Only for this server",
        Key::NotifyLevelAll => "All messages",
        Key::NotifyLevelMentions => "Only @mentions",
        Key::NotifyLevelNothing => "Nothing",
        Key::NotifyFollowGlobal => "Follow global setting",
        Key::NotifyFollowServer => "Use server default ({level})",
        Key::SettingsChannelsHeading => "Channels",
        Key::SettingsMutedChannels => "Muted channels",
        Key::SettingsMutedChannelsDesc => {
            "A muted channel only alerts you when a message mentions you"
        }
        Key::SettingsMutedChannelsEmpty => "Nothing is muted.",
        Key::SettingsUnmute => "Unmute",
        Key::NotifyMutedUntil => "Until {time}",
        Key::NotifyMutedUntilDate => "Until {date}, {time}",
        Key::NotifyUnknownChannel => "Channel {id}",
        Key::SettingsChannelLevels => "Channel notification overrides",
        Key::SettingsChannelLevelsDesc => {
            "Channels with their own level, whatever the server level is"
        }
        Key::SettingsChannelLevelsEmpty => "No channel has its own level.",
        Key::SettingsLevelReset => "Reset",
        Key::SettingsDesktopNotifications => "Desktop notifications",
        Key::SettingsDesktopNotificationsDesc => {
            "A popup for messages and mentions while the app is not in front"
        }
        Key::SettingsPermission => "System notification permission",
        Key::SettingsPermissionAllowed => "Allowed",
        Key::SettingsPermissionBlocked => "Blocked",
        Key::SettingsPermissionBlockedDesc => "Allow OwnCord in your system settings.",
        Key::SettingsPermissionAllow => "Allow notifications",
        Key::SettingsDesktopNotificationsBlocked => {
            "Blocked by your system. Allow notifications above."
        }
        Key::SettingsUnreadBadge => "Unread badge",
        Key::SettingsUnreadBadgeDesc => "The unread count on the taskbar button",
        Key::SettingsFlashTaskbar => "Flash taskbar",
        Key::SettingsFlashTaskbarDesc => {
            "The taskbar button lights up for messages while the app is not in front"
        }
        Key::SettingsSuppressEveryone => "Suppress @everyone and @here",
        Key::SettingsSuppressEveryoneDesc => "Messages that name you still alert you",
        Key::SettingsSoundsHeading => "Sounds",
        Key::SettingsSoundVolume => "App sounds volume",
        Key::SettingsPercent => "{percent}%",
        Key::SettingsSoundStyle => "Sound style",
        Key::SettingsSoundModern => "Modern",
        Key::SettingsSoundClassic => "Classic",
        Key::SettingsSoundTiles => "Play a sound for",
        Key::SettingsSoundTilesDesc => "Click to turn one on or off, the arrow plays it",
        Key::SettingsSoundMessage => "Messages",
        Key::SettingsSoundMention => "Mentions",
        Key::SettingsSoundRing => "Someone calls you",
        Key::SettingsSoundRingback => "Calling someone",
        Key::SettingsSoundJoinLeave => "Join and leave",
        Key::SettingsSoundMuteDeafen => "Mute and deafen",
        Key::SettingsSoundConnection => "Connection",
        Key::SettingsSoundPlay => "Play",
        Key::SettingsSoundStop => "Stop",
        Key::SettingOn => "On",
        Key::AccountNameEdit => "Edit",
        Key::AccountNameSave => "Save",
        Key::AccountNameNew => "New username",
        Key::AccountNameHint => "2 to 32 characters: letters, digits, '_', '.' and '-'.",
        Key::AccountNameLength => "Username must be 2 to 32 characters.",
        Key::AccountNameReserved => "Username is reserved.",
        Key::AccountNameInvisible => "Username must not contain invisible characters.",
        Key::AccountNameStart => "Username must start with a letter or digit.",
        Key::AccountNameChars => "Username may only contain letters, digits, '_', '.' and '-'.",
        Key::AccountNameMark => "Username has a combining mark that does not follow a letter.",
        Key::AccountNameMarks => "Username must not stack more than 2 combining marks.",
        Key::AccountNameTaken => "That username is already taken.",
        Key::AccountNameRefused => "The server did not accept that username.",
        Key::AccountNameChanged => "Username changed. Sign in with it from now on.",
        Key::AccountSecurityHeading => "Security",
        Key::AccountSecurityStep => "1 recommended step",
        Key::AccountSecuritySteps => "{count} recommended steps",
        Key::AccountSecurityAllSet => "All set",
        Key::AccountSecurityLoading => "Checking...",
        Key::AccountSecurityUnknown => "Unknown",
        Key::AccountSecurityLoadFailed => "Could not load this. Try again.",
        Key::AccountSecurityOwnPassword => "Enter your password",
        Key::AccountSecuritySubmit => "Submit",
        Key::AccountSecurityClose => "Close",
        Key::AccountSecurityDone => "Done",
        Key::AccountSecurityCopied => "Copied",
        Key::AccountSecurityWrongPassword => "That password is not right.",
        Key::AccountSecurityPasswordNeeded => "Password is required.",
        Key::AccountSecurityTooMany => "Too many attempts. Wait a while, then try again.",
        Key::AccountUnconfirmed => "The server did not confirm. The change may have been made.",
        Key::AccountPasswordUnconfirmed => {
            "The server did not confirm. Your password may have changed: if the old one stops \
             working, use the new one."
        }
        Key::AccountTwoFactorOnUnconfirmed => {
            "The server did not confirm. Two-factor may be on now: keep your backup codes and \
             check the status here."
        }
        Key::AccountTwoFactorOffUnconfirmed => {
            "The server did not confirm. Check the status here before you try again."
        }
        Key::AccountCodesUnconfirmed => {
            "The server did not confirm. Your old codes may have stopped working: make new ones \
             again."
        }
        Key::AccountKitUnconfirmed => {
            "The server did not confirm. Your old recovery kit may have stopped working: make a \
             new one again."
        }
        Key::AccountSecurityFailed => "That did not work. Check your connection and try again.",
        Key::AccountSecurityOthersStay => {
            "Changed, but your other devices or API tokens could not be signed out. Sign them out under Signed-in devices."
        }
        Key::AccountSecretTitle => "Close without saving it?",
        Key::AccountSecretBody => {
            "The recovery secret on screen is shown only once and cannot be shown again."
        }
        Key::AccountSecretClose => "Close anyway",
        Key::AccountSecretStay => "Go back",
        Key::AccountTwoFactorTitle => "Two-factor authentication",
        Key::AccountTwoFactorOn => "Enabled",
        Key::AccountTwoFactorOff => "Disabled, anyone with your password can sign in",
        Key::AccountTwoFactorEnable => "Enable 2FA",
        Key::AccountTwoFactorManage => "Manage",
        Key::AccountTwoFactorAbout => "Add an extra layer of security to your account.",
        Key::AccountTwoFactorScan => "Scan this QR code with your authenticator app:",
        Key::AccountTwoFactorEnterKey => "Or enter this key by hand:",
        Key::AccountTwoFactorCopyKey => "Copy key",
        Key::AccountTwoFactorShowLink => "Show setup link",
        Key::AccountTwoFactorBackup => "Save these backup codes now. You won't see them again:",
        Key::AccountTwoFactorCopyCodes => "Copy codes",
        Key::AccountTwoFactorCode => "6-digit code",
        Key::AccountTwoFactorVerify => "Verify & activate",
        Key::AccountTwoFactorCodeInvalid => "Please enter a valid 6-digit code.",
        Key::AccountTwoFactorCodeWrong => {
            "That code is not right. Check the time on your phone and try the next code."
        }
        Key::AccountTwoFactorExpired => "This setup timed out. Cancel and start again.",
        Key::AccountTwoFactorChanged => {
            "Two-factor authentication was changed on another device. This page shows it now."
        }
        Key::AccountTwoFactorProtected => "Your account is protected with 2FA.",
        Key::AccountTwoFactorDisable => "Disable 2FA",
        Key::AccountTwoFactorRequired => "2FA is required by this server and cannot be disabled.",
        Key::AccountTwoFactorNowOn => "Two-factor authentication enabled.",
        Key::AccountTwoFactorNowOff => "Two-factor authentication disabled.",
        Key::AccountCodesAbout => {
            "Emergency recovery codes let you sign in without your authenticator app. Making new ones ends the old ones."
        }
        Key::AccountCodesNew => "Make new recovery codes",
        Key::AccountCodesTitle => "Recovery codes",
        Key::AccountSecretShow => "Show",
        Key::AccountCodesSave => "Save these recovery codes now. You won't see them again:",
        Key::AccountKitTitle => "Recovery kit",
        Key::AccountKitReady => "Set up",
        Key::AccountKitUsed => "Used, you could be locked out if you lose your password",
        Key::AccountKitMissing => "Not set up, you could be locked out if you lose your password",
        Key::AccountKitAbout => {
            "A recovery kit signs you back in if you lose your password and your two-factor device. Keep it offline: anyone with it and your username can take over this account. Creating a new kit replaces the old one, and a kit works once."
        }
        Key::AccountKitCreate => "Create recovery kit",
        Key::AccountKitReplace => "Replace recovery kit",
        Key::AccountKitSave => {
            "Save this recovery kit secret now. You won't see it again. Store it somewhere safe and offline:"
        }
        Key::AccountKitCopy => "Copy secret",
        Key::AccountPasswordTitle => "Password",
        Key::AccountPasswordSet => "Set",
        Key::AccountPasswordChange => "Change...",
        Key::AccountPasswordOld => "Old password",
        Key::AccountPasswordNew => "New password",
        Key::AccountPasswordConfirm => "Confirm new password",
        Key::AccountPasswordSubmit => "Change password",
        Key::AccountPasswordEnterOld => "Enter your current password.",
        Key::AccountPasswordShort => "New password must be at least 8 characters.",
        Key::AccountPasswordMismatch => "Passwords do not match.",
        Key::AccountPasswordRefused => {
            "The server did not accept the new password. Pick a different, stronger one."
        }
        Key::AccountPasswordChanged => "Password changed. Your other devices were signed out.",
        Key::AccountPasswordTokens => {
            "Also revoke my API tokens. Bots and scripts that use them stop working."
        }
        Key::AccountSignedInTitle => "Signed-in devices",
        Key::AccountSignedInOne => "1 device",
        Key::AccountSignedInCount => "{count} devices",
        Key::AccountSignedInAbout => {
            "Every device signed in to your account. A device you sign out can no longer connect."
        }
        Key::AccountSignedInFailed => "Could not load your devices.",
        Key::AccountSignedInThis => "This device",
        Key::AccountSignedInNew => "New",
        Key::AccountSignedInNewOne => "1 new sign-in to review",
        Key::AccountSignedInNewCount => "{count} new sign-ins to review",
        Key::AccountSignedInDetail => "{ip} · Last used {time}",
        Key::AccountSignedInNoIp => "Unknown IP",
        Key::AccountSignedInDesktop => "OwnCord desktop",
        Key::AccountSignedInBrowser => "{browser} on {os}",
        Key::AccountSignedInUnknown => "Unknown device",
        Key::AccountSignedInEnd => "Sign out",
        Key::AccountSignedInEnded => "Device signed out. It can no longer connect.",
        Key::AccountSignedInEndFailed => "Failed to sign out the device.",
        Key::AccountSignedInAll => "Sign out everywhere",
        Key::AccountSignedInAllWarning => {
            "This signs out every device, including this one. You will need to sign in again here."
        }
        Key::AccountTokensTitle => "API tokens",
        Key::AccountTokensAbout => {
            "Tokens that let bots and scripts act as you. Revoke any you no longer use or do not recognise."
        }
        Key::AccountTokensDetail => "Created {created} · Last used {used}",
        Key::AccountTokensNever => "never",
        Key::AccountTokensRevoke => "Revoke",
        Key::AccountTokensRevoked => "API token revoked. It can no longer be used.",
        Key::AccountTokensRevokeFailed => "Failed to revoke the API token.",
        Key::AccountDeleteHeading => "Danger zone",
        Key::AccountDeleteAbout => "Permanently delete your account and all associated data.",
        Key::AccountDeleteTitle => "Delete account",
        Key::AccountDeleteWarning => {
            "Deletion is immediate and permanent: your account, messages and attachments are erased now and cannot be recovered. Server backups made before you delete keep a copy until they rotate out; if one is restored, your deletion is applied again. Images you shared may stay cached on other people's devices. Enter your password to confirm."
        }
        Key::AccountDeleteConfirm => "Confirm delete",
        Key::AccountDeleteLastAdmin => {
            "You are the last admin of this server, so this account cannot be deleted."
        }
        Key::AccountDeleteDone => "Account deleted.",
        Key::AccountSignInNoticeTitle => "Unreviewed sign-in to your account",
        Key::AccountSignInNoticeMore => "{detail}, and {count} more",
        Key::AccountSignInNoticeReview => "Review devices",
        Key::PrivacyDmHeading => "Direct messages",
        Key::PrivacyDmLoading => "Loading your direct message settings...",
        Key::PrivacyDmLoadFailed => "Couldn't load your direct message settings.",
        Key::PrivacyRetry => "Retry",
        Key::PrivacySaveFailed => "Couldn't save that change. Your settings are unchanged.",
        Key::PrivacyRateLimited => "Too many changes in a minute. Try again shortly.",
        Key::PrivacyAllowDms => "Allow direct messages from server members",
        Key::PrivacyAllowDmsDesc => {
            "When this is off, members you haven't accepted or messaged first can't start a direct message with you."
        }
        Key::PrivacyRequests => "Message requests",
        Key::PrivacyRequestsDesc => {
            "When this is off, a first message from someone you haven't accepted goes straight to your direct messages instead of Requests."
        }
        Key::PrivacyRequestsDisabled => {
            "Turn on direct messages from server members to change this."
        }
        Key::PrivacyBlockedHeading => "Blocked users",
        Key::PrivacyBlockedDesc => {
            "People you've blocked can't message you and their messages are hidden. Unblock someone to hear from them again."
        }
        Key::PrivacyBlockedLoading => "Loading blocked users...",
        Key::PrivacyBlockedLoadFailed => "Couldn't load your blocked users.",
        Key::PrivacyBlockedEmpty => "You haven't blocked anyone.",
        Key::PrivacyUnblock => "Unblock",
        Key::PrivacyUnknownUser => "Unknown user",
        Key::SettingOff => "Off",
        Key::ThemeDark => "Dark",
        Key::ThemeNeonGlow => "Neon glow",
        Key::ThemeMidnight => "Midnight",
        Key::ThemeGunmetal => "Gunmetal",
        Key::ThemeLight => "Light",
        Key::ThemeSystem => "Match my computer",
        Key::SettingsInputDevice => "Input device",
        Key::SettingsOutputDevice => "Output device",
        Key::SettingsInputVolume => "Input volume",
        Key::SettingsOutputVolume => "Output volume",
        Key::SettingsDeviceDefault => "System default",
        Key::SettingsDeviceMissing => "{name} (not connected)",
        Key::KeybindsNavigation => "Navigation",
        Key::KeybindsMessages => "Messages",
        Key::KeybindsQuickSwitcher => "Quick switcher",
        Key::KeybindsNextChannel => "Previous / next channel",
        Key::KeybindsCloseOverlay => "Close overlay / cancel",
        Key::KeybindsEditLast => "Edit last message",
        Key::KeybindsZoom => "Zoom in / out / reset",
        Key::KeybindsEditLastNote => "In an empty message box.",
        Key::VoiceKeysHeading => "Voice keys",
        Key::VoiceKeysEverywhere => {
            "These also work while another app is in front. Press a key to test it."
        }
        Key::VoiceKeysPortal => {
            "Your desktop manages these keys. They work while another app is in front too, but your desktop keeps them for OwnCord, so choose keys you do not need elsewhere. Press a key to test it."
        }
        Key::VoiceKeysHereOnly => {
            "Mute and deafen work while OwnCord is in front. This desktop gives an app no keys while another one is in front, so push to talk cannot work here."
        }
        Key::VoiceKeysSetUp => "Set up global keys",
        Key::VoiceKeysSystem => "Change in system settings",
        Key::VoiceKeysWhere => {
            "To change these keys, open the shortcut settings of your desktop: GNOME Settings > Keyboard > Shortcuts, or KDE System Settings > Shortcuts."
        }
        Key::VoiceKeysUnnamed => {
            "Your desktop knows these keys but does not say which they are. Assign them in its own settings: push-to-talk, toggle-mute and toggle-deafen."
        }
        Key::VoiceKeysRefused => {
            "Your desktop refused global keys for OwnCord. Restart OwnCord. If it keeps happening, check that xdg-desktop-portal is running."
        }
        Key::VoiceKeysCancelled => "Cancelled. No key was changed.",
        Key::VoiceKeysFailed => "Your desktop could not set up global keys. Try again.",
        Key::VoiceKeyTalk => "Push to talk",
        Key::VoiceKeyHeld => "Held now",
        Key::VoiceKeyNotPressed => "Not pressed",
        Key::VoiceKeyUnavailable => "Not possible here",
        Key::VoiceKeyNotSet => "Not set",
        Key::VoiceKeySetInDesktop => "Set in your desktop",
        Key::VoiceKeyChange => "Change",
        Key::VoiceKeyClear => "Clear",
        Key::VoiceKeyReset => "Reset",
        Key::VoiceKeySet => "Set",
        Key::VoiceKeyPress => "Press a key...",
        Key::VoiceKeyPressFunction => "Press F1 to F24...",
        Key::VoiceKeyAsking => "Waiting for your desktop...",
        Key::VoiceKeyTaken => "That combination is already used by another shortcut.",
        Key::VoiceKeyUsedBy => "That key is already used by {action}.",
        Key::VoiceKeyTalkOff => {
            "Push to talk is off, so its key does nothing. Turn it on in Voice & video under Input mode."
        }
        Key::VoiceKeyRelease => "Keep talking after release",
        Key::VoiceKeyReleaseDesc => "So the end of your sentence is not cut off",
        Key::VoiceKeyMs => "{ms} ms",
        Key::VoiceKeyDisconnect => "Disconnect from voice",
        Key::VoiceKeyDisconnectDesc => "Ctrl + Shift with this key, while OwnCord is in front.",
        Key::KeybindsCommunication => "Communication",
        Key::SettingsAboutApp => "OwnCord desktop",
        Key::SettingsAboutVersion => "Version",
        Key::SettingsAboutLicence => "Licence",
        Key::SettingsAboutLicenceValue => "AGPL-3.0",
        Key::Unmute => "Unmute",
        Key::Undeafen => "Undeafen",
        Key::MicAfkLocked => "You can't speak in the AFK channel",
        Key::MicWaitsForKey => "Push to talk: hold your key to talk",
        Key::TalkNotWorking => {
            "Push to talk is not working, so your microphone opens when you speak. Look under Keybinds."
        }
        Key::MutedByModerator => "You were muted by a moderator",
        Key::DeafenedByModerator => "You were deafened by a moderator",
        Key::MicInputMode => "Input mode",
        Key::MicInputModeDesc => "Send when you speak, or only while you hold a key",
        Key::MicModeVoice => "Voice activity",
        Key::MicModeNoKey => {
            "Push to talk has no key yet, so your microphone still opens when you speak. Pick a key under Keybinds."
        }
        Key::MicModeUnseen => {
            "Push to talk cannot see your key on this desktop now, so your microphone still opens when you speak. Look under Keybinds."
        }
        Key::MicSensitivityHeading => "Input sensitivity",
        Key::MicSensitivity => "Sensitivity",
        Key::MicSensitivityDesc => "Automatic learns your room, Manual uses the handle",
        Key::MicAutomatic => "Automatic",
        Key::MicManual => "Manual",
        Key::MicDecibels => "{db} dB",
        Key::MicDecibelsUnknown => "\u{2013} dB",
        Key::MicLevelMuted => "Your microphone is muted in the call. Unmute to see its level.",
        Key::MicLevelNone => "No sound from this microphone.",
        Key::MicProcessingHeading => "Microphone processing",
        Key::MicNoise => "Noise suppression",
        Key::MicNoiseDesc => {
            "Strong also removes keyboard, pets and other sounds that are not speech"
        }
        Key::MicNoiseNormal => "Normal",
        Key::MicNoiseStrong => "Strong",
        Key::MicEcho => "Echo cancellation",
        Key::MicEchoDesc => "Reduce echo from speakers feeding back into microphone",
        Key::MicAutoGain => "Automatic gain control",
        Key::MicAutoGainDesc => "Automatically adjust microphone volume",
        Key::VolumeReset => "Reset to 100%",
        Key::VolumeMuteForMe => "Mute for me",
        Key::ParticipantMutedForYou => "Muted for you",
        Key::VoicePasswordTitle => "Password required",
        Key::VoicePasswordHelp => "{channel} is protected by a password. Enter it to join.",
        Key::VoicePasswordField => "Password",
        Key::VoicePasswordJoin => "Join",
        Key::VoicePasswordWrong => "Wrong password",
        Key::VoicePasswordTooMany => "Too many tries, wait a minute",
        Key::VoiceChannelUnnamed => "another voice channel",
        Key::VoiceJoinNoAnswer => "Could not join voice: the server did not answer. Try again.",
        Key::CallPingQuality => "Ping {ms} ms. Quality: {quality}",
        Key::LinkOpen => "Connection details",
        Key::LinkTitle => "Connection",
        Key::LinkPing => "ms ping",
        Key::LinkSecondsAgo => "{count} s ago",
        Key::LinkMinutesAgo => "{count} min ago",
        Key::LinkNow => "now",
        Key::LinkUpload => "Upload",
        Key::LinkDownload => "Download",
        Key::LinkIdle => "Idle",
        Key::LinkOnePacket => "1 packet",
        Key::LinkPackets => "{count} packets",
        Key::LinkNoPackets => "no packets",
        Key::LinkSession => "This session",
        Key::RoomInfoTitle => "INFO \u{b7} {name}",
        Key::RoomInfoUsers => "Users",
        Key::RoomInfoUsersOf => "{count} / {max}",
        Key::RoomInfoAudio => "Audio",
        Key::RoomInfoAudioLow => "Low",
        Key::RoomInfoAudioMedium => "Medium",
        Key::RoomInfoAudioHigh => "High",
        Key::RoomInfoKbps => "{kbps} kbps",
        Key::RoomInfoNotKnown => "Not known",
        Key::RoomInfoSecurity => "Security",
        Key::RoomInfoUnsecured => "Unsecured",
        Key::RoomInfoBlocked => "Blocked ({count})",
        Key::RoomInfoNewKey => "New key ({count})",
        Key::ShieldOwn => {
            "Your safety number: {number} · Compare it with the number they see for you"
        }
        Key::ShieldVerified => {
            "Same key as before · Safety number: {number} · Compare it with them to confirm it is them"
        }
        Key::ShieldFirstSight => {
            "First key seen for them, now saved · Safety number: {number} · Compare it with them to confirm it is them"
        }
        Key::ShieldChanged => {
            "Key changed, not yet confirmed · Safety number: {number} · Compare it with them to confirm it is them"
        }
        Key::ShieldBlocked => "Blocked: this key is new and not trusted yet. Click to review",
        Key::ShieldUnverified => {
            "Blocked: this participant's key is missing or its signature is invalid"
        }
        Key::ShieldUnknown => {
            "Could not check this participant's identity: the saved keys can't be read or added to, so they are blocked until that works again"
        }
        Key::TrustedKeysTitle => "Keys you trust for {name}",
        Key::TrustedKeysHelp => {
            "Compare the number with what {name} sees for themselves, in person or by phone."
        }
        Key::TrustedKeysInCall => "In this call",
        Key::TrustedKeysInCallChanged => "In this call · changed, not confirmed",
        Key::TrustedKeysOlder => "Older key",
        Key::TrustedKeysConfirm => "Confirm",
        Key::TrustedKeysForget => "Forget",
        Key::TrustedKeysNone => "No saved keys for {name} yet.",
        Key::TrustedKeysUnreadable => "Couldn't read the saved keys. Try again.",
        Key::TrustedKeysConfirmFailed => "Couldn't confirm that key. Try again.",
        Key::TrustedKeysForgetFailed => "Couldn't forget that key. Try again.",
        Key::TrustedKeysNotSaved => {
            "Your change to the keys works now, but it couldn't be saved. After a restart you are asked again."
        }
        Key::TrustedKeysDone => "Done",
        Key::IdentityTitle => "Identity not verified",
        Key::IdentityHelp => {
            "This participant is blocked from the encrypted call: they use a key you haven't seen before, and there is no room for another. This can be a new device, but it can also mean that someone changed their key. Compare the number with them, in person or by phone, before you trust it."
        }
        Key::IdentityNote => {
            "Trusting adds this key and forgets an old one, an unconfirmed one first. You can forget other keys from their shield."
        }
        Key::IdentityPerson => "Participant",
        Key::IdentityNewKey => "New key",
        Key::IdentityTrust => "Trust this key",
        Key::IdentityTrustFailed => {
            "Couldn't save the new security key, so the participant stays blocked. Try again."
        }
        Key::VoicePeerKeyChanged => {
            "{name} is using a key you haven't seen before. The call continues. If you didn't expect this, compare safety numbers with them."
        }
        Key::RoomInfoQuality => "Quality",
        Key::RoomInfoLoss => "{percent}% loss",
        Key::RoomInfoNotMeasured => "Not measured",
        Key::RoomInfoStreams => "Streams",
        Key::RoomInfoNoStreams => "None",
        Key::RoomInfoScreen => "{name} \u{b7} screen",
        Key::RoomInfoCamera => "{name} \u{b7} camera",
        Key::RoomInfoYou => "You",
        Key::QualityGood => "Good",
        Key::QualityFair => "Fair",
        Key::QualityPoor => "Poor",
        Key::QualityBad => "Bad",
        Key::ParticipantMutedByModerator => "Muted by a moderator",
        Key::ParticipantDeafenedByModerator => "Deafened by a moderator",
        Key::ParticipantDeafened => "Deafened",
        Key::VoiceConnected => "Voice connected",
        Key::VoiceConnecting => "Connecting\u{2026}",
        Key::VoiceSecuring => "Securing\u{2026}",
        Key::VoiceReconnecting => "Reconnecting\u{2026}",
        Key::VoiceJoinFailed => "Failed to join voice \u{2014} connection error",
        Key::VoiceLost => "Voice connection lost \u{2014} failed to reconnect",
        Key::VoiceNotSecured => {
            "Couldn't secure the voice call \u{2014} no encryption key arrived. Try joining again."
        }
        Key::VoiceDisconnected => "Voice connection lost \u{2014} disconnected",
        Key::VoiceChannelFull => "That voice channel is full",
        Key::VoiceJoinForbidden => "You don't have permission to join that voice channel",
        Key::VoiceJoinRefused => "Could not join voice. Try again.",
        Key::VoiceIdentityUnavailable => {
            "Couldn't get your voice key from the system keyring. Unlock it, then join again."
        }
        Key::VoiceIdentityDamaged => {
            "Your saved voice key is damaged. Remove this server and add it again to get a new one."
        }
        Key::VoiceKicked => "You were disconnected from voice",
        Key::VoiceElsewhere => "Your call goes on on another device",
        Key::VoiceMovedAfk => "Moved to {channel} because you were idle",
        Key::VoiceMovedBy => "{name} moved you to {channel}",
        Key::VoiceMoved => "You were moved to {channel}",
        Key::VoiceAfkUnnamed => "the AFK channel",
        Key::VoiceInputSwitched => "Audio device disconnected \u{2014} switched to default",
        Key::VoiceOutputSwitched => "Audio output device disconnected \u{2014} switched to default",
        Key::VoiceNoInput => "No audio input device available",
        Key::VoiceNoOutput => "No audio output device available",
        Key::VoiceInputFailed => "The microphone could not be opened",
        Key::VoiceOutputFailed => "The audio output could not be opened",
        Key::VoiceMicNotSent => "Your microphone could not be sent to the call. Trying again.",
        Key::VoiceSecured => "Secured",
        Key::VoiceSecuredTooltip => "End-to-end encrypted",
        Key::VoicePing => "{ms} ms",
        Key::VoiceCamera => "Camera",
        Key::VoiceScreenShare => "Screenshare",
        Key::VoiceMusic => "Share music",
        Key::VoiceLeave => "Disconnect",
        Key::VoiceNotAvailable => "Not available yet",
        Key::VoiceUnknownMember => "Unknown member",
        Key::CallStage => "Stage",
        Key::CallGrid => "Grid",
        Key::CallStageHint => "Watch a stream or show your camera to use Stage",
        Key::CallChatResize => "Drag to resize the chat",
        Key::CallChat => "Chat",
        Key::CallView => "View",
        Key::CallViewPeople => "Show people without video",
        Key::CallViewSelf => "Show my camera",
        Key::CallViewStrip => "Show the people strip",
        Key::CallSharingOne => "{name} is sharing their screen",
        Key::CallSharingMe => "You are sharing your screen",
        Key::CallSharingMore => "{name} and {count} more are sharing",
        Key::CallDeafen => "Deafen",
        Key::CallCamera => "Camera",
        Key::CallCameraOff => "Turn off camera",
        Key::CallCameraOn => "Turn on camera",
        Key::CallCameraStarting => "Turning on your camera\u{2026}",
        Key::CallCameraPick => "Choose a camera",
        Key::CallCameraDefault => "Default camera",
        Key::CallCameraNone => "No camera found",
        Key::CallPeople => "People",
        Key::CallLeaveShort => "Leave",
        Key::CallLine => "{channel} \u{00b7} {count} in call",
        Key::CallWatch => "Watch stream",
        Key::CallShowCamera => "Show camera",
        Key::CallStopWatching => "Stop watching",
        Key::CallStopCamera => "Hide camera",
        Key::CallPin => "Pin",
        Key::CallUnpin => "Unpin",
        Key::CallFullScreen => "Full screen (F)",
        Key::CallExitFullScreen => "Exit full screen (F)",
        Key::CallMenuFullScreen => "Full screen",
        Key::CallToStage => "Put on stage",
        Key::CallOffStage => "Take off stage",
        Key::CallSmall => "Small",
        Key::CallMedium => "Medium",
        Key::CallLarge => "Large",
        Key::CallMessage => "Message",
        Key::CallHideSelf => "Hide my camera",
        Key::CallRefused => "This video is not encrypted, so OwnCord does not show it",
        Key::CallAlone => "You are the only one here",
        Key::CallPopOut => "Pop out",
        Key::CallPoppedOut => "Playing in a pop-out window",
        Key::CallBringBack => "Bring back",
        Key::CallPopOutAll => "Pop out call",
        Key::CallBringBackAll => "Bring the call back",
        Key::CallKeepAbove => "Keep on top",
        Key::CallKeepAboveOff => "No longer keep on top",
        Key::CallCloseWindow => "Close",
        Key::CallWindowTitle => "{name} \u{2014} OwnCord",
        Key::CameraNoCamera => "No camera is connected",
        Key::CameraDenied => {
            "Your system keeps OwnCord from the camera. Allow it in the privacy settings."
        }
        Key::CameraBusy => "Another app is using the camera",
        Key::CameraUnsupported => "Parts your system needs for the camera are not installed",
        Key::CameraStopped => "The camera was unplugged or stopped",
        Key::CameraFailed => "The camera could not be opened",
        Key::CameraNotAllowed => "You may not show your camera in this channel",
        Key::CameraNotSent => "The camera could not be sent to the call",
        Key::CameraOpening => "Opening the camera\u{2026}",
        Key::CameraLimit => "This channel has reached its video limit",
        Key::CameraRefused => "The server did not turn your camera on",
        Key::CameraHeading => "Camera",
        Key::CameraDevice => "Video device",
        Key::CameraOff => "Camera off",
        Key::CameraPreview => "Preview camera",
        Key::CameraStopPreview => "Stop preview",
        Key::CameraMirror => "Mirror my camera preview",
        Key::CameraMirrorDesc => "Only your own view; others see you as you are",
        Key::CameraQuality => "Camera quality",
        Key::CameraLow => "Low",
        Key::CameraLowDesc => "Low is 360p",
        Key::CameraMedium => "Medium",
        Key::CameraMediumDesc => "Medium is 720p",
        Key::CameraHigh => "High",
        Key::CameraHighDesc => "High is 1080p",
        Key::CameraSource => "Source",
        Key::CameraSourceDesc => "Source is what the camera gives, up to 4K",
        Key::CameraAutoPlay => "Automatically play cameras",
        Key::CameraAutoPlayDesc => "Off: each camera waits for a click",
        Key::VideoFormat => "Video format",
        Key::VideoFormatDesc => {
            "How your video is packed for the call. Automatic suits most computers"
        }
        Key::GraphicsCard => "Graphics card for video",
        Key::GraphicsCardDesc => "Restart OwnCord to apply",
        Key::GraphicsCardMissing => "The card you picked is not in this PC, so Auto is used",
        Key::GraphicsCardFailed => {
            "OwnCord did not start on the card you picked, so it is back on Auto"
        }
        Key::GraphicsCardAuto => "Auto",
        Key::SettingAutomatic => "Automatic",
        Key::VideoFormatVp8 => "VP8",
        Key::VideoFormatH264 => "H.264",
        Key::VideoFormatVp9 => "VP9",
        Key::KeybindsToggleCamera => "Turn camera on / off",
        Key::KeybindsInCallNote => "In a call.",
        Key::KeybindsFullScreen => "Full screen",
        Key::KeybindsFullScreenNote => "For the video under the pointer or on the stage.",
        Key::Live => "LIVE",
        Key::Close => "Close",
        Key::ToastDismiss => "Dismiss notification",
        Key::ToastCopied => "Copied",
        Key::ToastLinkCopied => "Link copied",
        Key::DownloadSaved => "Saved {name}",
        Key::DownloadOpen => "Open",
        Key::DownloadShowInFolder => "Show in folder",
        Key::ToastMessageLinkCopied => "Message link copied",
        Key::ToastPinned => "Message pinned",
        Key::ToastUnpinned => "Message unpinned",
        Key::ToastPinFailed => "Failed to pin message",
        Key::ToastUnpinFailed => "Failed to unpin message",
        Key::ToastDeleteFailed => "Couldn't delete the message",
        Key::ToastEditFailed => "Couldn't edit the message",
        Key::SaveUnavailable => "This system has no save dialog, so the file was not saved",
        Key::ToastEditUnconfirmed => {
            "Your edit was not confirmed. Edit the message again to check it."
        }
        Key::ToastEditDeleted => "The message you were editing was deleted",
        Key::ToastEditRowGone => {
            "The message you were editing is no longer shown. Your text is kept."
        }
        Key::ReactionLimit => "This message has reached the reaction limit (20)",
        Key::ReactionSlowDown => "Slow down! Please wait before reacting again.",
        Key::ReactionFailed => "Couldn't change your reaction",
        Key::ReactionChannelLocked => "You can't add reactions in this channel",
        Key::ReactionTimedOut => "You can't add reactions until {time}",
        Key::MarkUnreadSlowDown => "Too many Mark Unread requests. Slow down.",
        Key::MarkUnreadFailed => "Couldn't mark it unread.",
        Key::MarkUnreadNotSent => "Couldn't mark it unread. Check your connection.",
        Key::JumpChannelGone => "That channel isn't available",
        Key::JumpGone => "That message no longer exists",
        Key::JumpFailed => "Couldn't jump to that message",
        Key::ToastUserIdCopied => "User ID copied",
        Key::DmCreateFailed => "Failed to create DM",
        Key::DmRefused => "You can't message this user right now.",
        Key::ChatChannelGone => "You no longer have access to this channel, or it was deleted",
        Key::DmClosedElsewhere => "This conversation was closed",
        Key::DmGroupLeft => "You're no longer in this group conversation",
        Key::DmMarkRead => "Mark As Read",
        Key::DmMute => "Mute Conversation",
        Key::DmUnmute => "Unmute Conversation",
        Key::TrayShowHide => "Show/Hide",
        Key::TrayQuit => "Quit",
        Key::TrayTooltip => "OwnCord",
        Key::TrayTooltipUnreadOne => "OwnCord \u{2014} 1 unread mention",
        Key::TrayTooltipUnread => "OwnCord \u{2014} {count} unread mentions",
        Key::NoticeInPlace => "{author} in {place}",
        Key::NoticeMentioned => "{author} mentioned you in {place}",
        Key::NoticeNewIn => "New message in {place}",
        Key::NoticeMentionedIn => "You were mentioned in {place}",
        Key::NoticeInThread => "{channel} \u{203a} {thread}",
        Key::NoticeChannelFallback => "Channel {id}",
        Key::NoticeSpoiler => "Spoiler",
        Key::SpoilerHidden => "(spoiler)",
        Key::NoticeAttachmentOne => "sent an attachment",
        Key::NoticeAttachmentOther => "sent {count} attachments",
        Key::NoticeStreamerTitle => "OwnCord",
        Key::ImageUnavailable => "Image unavailable",
        Key::ImageTooLarge => "Too large to show here",
        Key::RetryImage => "Retry image",
        Key::Download => "Download",
        Key::Downloading => "Downloading {percent}%",
        Key::DownloadFailed => "Download failed",
        Key::DownloadFailedStatus => "Download failed: server returned {status}",
        Key::DownloadNoConnection => "Download failed: no connection",
        Key::DownloadTooLarge => "Download failed: the file is too large",
        Key::DownloadNotWritten => "Download failed: the file could not be written",
        Key::PictureCopy => "Copy Image",
        Key::PictureCopyLink => "Copy Link",
        Key::PictureOpenLink => "Open Link",
        Key::PictureSave => "Save Image",
        Key::PictureCopied => "Image copied",
        Key::PictureCopyFailed => "Couldn't copy the image",
        Key::PictureLinkCopied => "Link copied",
        Key::PictureSpoiler => "Spoiler",
        Key::GifMark => "GIF",
        Key::GifPlay => "Play GIF",
        Key::GifPause => "Pause GIF",
        Key::StickerDeleted => "Deleted sticker: {name}",
        Key::StickerQuote => "Sticker: {name}",
        Key::ClipPlay => "Play",
        Key::ClipPause => "Pause",
        Key::ClipMute => "Mute clips",
        Key::ClipUnmute => "Unmute clips",
        Key::ClipFailed => "Can't play this file",
        Key::VideoOpen => "Open in your video player",
        Key::VideoOpening => "Opening {percent}%",
        Key::VideoFailed => "Can't open this video",
        Key::YouTubePlay => "Play on YouTube",
        Key::YouTubeNote => "Play on YouTube opens your browser",
        Key::YouTubeFallbackTitle => "YouTube Video",
        Key::PreviewFailed => "Preview unavailable",
        Key::PreviewRetry => "Retry preview",
        Key::ExternalLoad => "Load external content from {host}",
        Key::ViewerZoomIn => "Zoom in",
        Key::ViewerZoomOut => "Zoom out",
        Key::ViewerZoom => "{percent}%",
        Key::ViewerFit => "Fit to window",
        Key::ViewerCopy => "Copy image",
        Key::ViewerCopyLink => "Copy link",
        Key::ViewerSave => "Save",
        Key::ViewerOpen => "Open original in browser",
        Key::ViewerPrevious => "Previous image",
        Key::ViewerNext => "Next image",
        Key::ViewerPosition => "{index} of {total}",
        Key::ViewerDimensions => "{width} \u{d7} {height}",
        Key::ViewerFullFailed => "Full-size image unavailable",
        Key::ExternalConsentTitle => "Load external content on this server?",
        Key::ExternalConsentBody => {
            "This content is fetched from your computer, so the site it comes from can see your IP address. Link previews built by your server never need this."
        }
        Key::ExternalConsentAuto => "Load automatically on this server",
        Key::ExternalConsentAsk => "Ask each time",
        Key::NoticeStreamerBody => "New message",
        Key::NoticeWebhookTagged => "{name} (BOT)",
        Key::NoticeWebhookUnknown => "Webhook",
        Key::NoticeCalling => "{name} is calling you",
        Key::NoticeMissedCall => "Missed call from {name}",
        Key::CallMissedGroup => "Missed call in {name}",
        Key::DmWaiting => "Waiting for {name} to accept your message request.",
        Key::DmWaitingCalls => "Calls work once they accept.",
        Key::DmWaitingCall => "{action} ({name} may not have accepted your request yet)",
        Key::DmMarkIncoming => "Incoming call…",
        Key::DmMarkInCall => "In call",
        Key::DmPeopleCall => "Call {name}",
        Key::CallNeedsAcceptance => "Calls work once {name} accepts your message request",
        Key::CallOtherPerson => "the other person",
        Key::VoiceRoomNearLimit => {
            "{name} has {users} people in voice. Its limit is {limit}; you can change it in the admin panel."
        }
        Key::VoiceRoomNoLimit => {
            "{name} has {users} people in voice. Rooms above {measured} were not tested on a small server."
        }
        Key::VoiceRoomUnnamed => "A voice room",
        Key::VoiceActionForbidden => "You don't have permission to do that",
        Key::VoiceActionFailed => "That did not work. Try again.",
        Key::NoticeOpen => "Open",
        Key::TotpBack => "Back to sign in",
        Key::CertCopy => "Copy",
        Key::MentionUnknownUser => "@unknown-user",
        Key::MentionDeletedRole => "@deleted-role",
        Key::CodeCopy => "Copy",
        Key::CodeCopied => "Copied!",
        Key::ChannelGoTo => "Go to {channel}",
        Key::MessageJumpIn => "Jump to message in {channel}",
        Key::MessageLinkJump => "{channel} › Jump",
        Key::RelNow => "now",
        Key::RelIn => "in {amount}",
        Key::RelAgo => "{amount} ago",
        Key::RelSecond => "1 second",
        Key::RelSeconds => "{n} seconds",
        Key::RelMinute => "1 minute",
        Key::RelMinutes => "{n} minutes",
        Key::RelHour => "1 hour",
        Key::RelHours => "{n} hours",
        Key::RelDay => "1 day",
        Key::RelDays => "{n} days",
        Key::RelMonth => "1 month",
        Key::RelMonths => "{n} months",
        Key::RelYear => "1 year",
        Key::RelYears => "{n} years",
        Key::CertCopied => "Copied",
        Key::CertCompareLabel => "Fingerprint from the server owner (optional)",
        Key::CertComparePlaceholder => "Paste it here to compare",
        Key::CertCompareMatch => "Matches, character for character",
        Key::CertCompareMismatch => "Does not match",
        Key::CertCheckedWithOwner => "I checked the new fingerprint with the server owner",
        Key::ServersHeading => "Servers",
        Key::ServersEmpty => "No saved servers yet — add one below.",
        Key::ServersAdd => "Add Server",
        Key::BackToServer => "Back to {server}",
        Key::AddMenu => "Add or join a server",
        Key::AddMenuAdd => "Add a server",
        Key::AddMenuJoin => "Join with an invite link",
        Key::JoinLabel => "Paste an invite link or code",
        Key::JoinPlaceholder => "owncord://invite/…",
        Key::JoinContinue => "Continue",
        Key::JoinInvalid => "That isn't a valid invite link.",
        Key::InviteJoin => "Join with an invite",
        Key::InviteJoinServer => "Join {server}",
        Key::InviteAlreadyIn => "You're already in this server",
        Key::ErrorTotpExpired => {
            "This sign-in took too long or had too many wrong codes. Sign in again."
        }
        Key::RecoveryCodesNone => {
            "That was your last recovery code for {server}. Make new ones in Settings > Account."
        }
        Key::RecoveryCodesLeft => {
            "Recovery codes left for {server}: {count}. Make new ones in Settings > Account."
        }
        Key::PasswordNotSaved => {
            "Your password for {server} could not be saved on this PC. You will need it at the next sign-in."
        }
        Key::NoKeychain => {
            "Your system keychain is not available, so nothing about {server} is kept after you quit: sign-ins and drafts. Voice calls need it too. Unlock it and sign in again."
        }
        Key::LogOutNotRemoved => {
            "You are logged out of {server}, but what this PC saved for the account could not all be removed. OwnCord tries again at the next start."
        }
        Key::LogOutNotTold => {
            "You are logged out on this PC, but {server} did not get the message. The sign-in stays valid there until it expires."
        }
        Key::ServerNotCleared => {
            "{server} was removed, but not everything saved for it could be removed or signed out."
        }
        Key::ServerLastUser => "{user} \u{b7} {when}",
        Key::ServerNever => "Never",
        Key::ServerNotifications => "Notification settings",
        Key::ServerMarkRead => "Mark as read",
        Key::ServerCopyAddress => "Copy server address",
        Key::ServerRemoveAsk => "Remove server…",
        Key::ImportTitle => "Bring over your servers?",
        Key::ImportFound => "We found the OwnCord app on this PC with {count} servers.",
        Key::ImportFoundOne => "We found the OwnCord app on this PC with 1 server.",
        Key::ImportMore => "+{count} more",
        Key::ImportPinsCome => "Trusted certificates and voice keys come along.",
        Key::ImportNoPasswords => "Passwords are not copied: sign in once on each.",
        Key::ImportNotNow => "Not now",
        Key::ImportButton => "Import {count} servers",
        Key::ImportButtonOne => "Import 1 server",
        Key::ImportDoneImported => "{count} servers imported",
        Key::ImportDoneImportedOne => "1 server imported",
        Key::ImportDoneAlready => ", {count} already here",
        Key::ImportRowImported => "Imported",
        Key::ImportRowAlready => "Already here",
        Key::ImportRowSkipped => "Not added",
        Key::ImportDoneNote => "Sign in once on each; passwords were not copied.",
        Key::ImportDonePinsMissed => {
            "Some trusted certificates or voice keys could not be copied. You will be asked to confirm those servers again."
        }
        Key::ImportDoneSettings => "Your theme and other settings came along too.",
        Key::ImportDone => "Done",
        Key::ImportLink => "Import from the OwnCord app",
        Key::AdvancedGeneral => "General",
        Key::DeveloperMode => "Developer mode",
        Key::DeveloperModeDesc => "Add Copy Message ID to right-click menus",
        Key::CloseToTray => "Close to tray",
        Key::CloseToTrayDesc => {
            "Closing the window keeps OwnCord running in the tray, if your desktop shows one. Quit from the tray menu."
        }
        Key::ImportHeading => "Import",
        Key::ImportDesc => {
            "Bring over the saved servers, trusted certificates and settings of the OwnCord app on this PC."
        }
        Key::ImportOpen => "Import\u{2026}",
        Key::StorageHeading => "Storage & cache",
        Key::ClearImages => "Clear image cache",
        Key::ClearImagesDesc => {
            "Remove cached images and link previews. They will be re-downloaded as needed."
        }
        Key::ClearLogs => "Clear log files",
        Key::ClearLogsDesc => "Remove the log files and the event log from this PC.",
        Key::ClearAll => "Clear all cache & restart",
        Key::ClearAllDesc => {
            "Remove cached images and logs, and restart the app. Settings go back to their defaults. Your servers, sign-ins, drafts, theme, notification levels, muted channels and volumes per person are kept."
        }
        Key::CacheClearRestart => "Clear & restart",
        Key::CacheClearConfirm => "Are you sure? Click again",
        Key::CacheClear => "Clear",
        Key::CacheClearing => "Clearing\u{2026}",
        Key::CacheCleared => "Cleared!",
        Key::CacheClearFailed => "Failed",
        Key::ServersMenu => "Server options",
        Key::ServersRemove => "Remove server",
        Key::ServersRemoveTitle => "Remove saved server?",
        Key::ServersRemoveBody => {
            "Remove {name} from this app? Your account on the server is not touched. You can add it again, but the saved sign-in is deleted."
        }
        Key::SavedPinsUnreadable => {
            "Saved certificates could not be read from {path}. Sign-in is off, so a changed certificate cannot pass as a new server. Fix or remove that file, then restart OwnCord."
        }
        Key::SaveFailing => {
            "OwnCord can't save your latest changes. Free up disk space or close programs that hold its files. It keeps trying."
        }
        Key::SavedFolderUnusable => {
            "OwnCord can't use its folder {path}, so nothing saved was loaded. Sign-in is off, so a changed certificate cannot pass as a new server. Free up disk space or fix the folder's permissions, then restart OwnCord."
        }
        Key::SavedServersUnreadable => {
            "Saved servers could not be read from {path}. The list starts empty and changes are not saved until the file is fixed or removed."
        }
        Key::SavedVoicePinsUnreadable => {
            "Saved voice security keys could not be read from {path}. Voice calls are off this run. Fix that file, then restart OwnCord."
        }
        Key::SavedSettingsUnreadable => {
            "Settings could not be read from {path}. OwnCord uses its defaults this run and changes are not saved until the file is fixed or removed."
        }
        Key::SavedFileNewer => {
            "{path} was saved by a newer version of OwnCord. Changes are not saved this run."
        }
        Key::ServersRemoveConfirm => "Remove",
        Key::ServersAddNameLabel => "Server Name",
        Key::ServersAddNamePlaceholder => "My Server",
        Key::ServersAddHostLabel => "Host Address",
        Key::ServersAddInvalidHost => "Invalid server address (expected host or host:port)",
        Key::ServersAddDuplicate => "This server is already in your list.",
        Key::ServersAddFull => "The saved-server list is full. Remove a server first.",
        Key::TabsMore => "+{count}",
        Key::ReplyDeleted => "Original message was deleted",
        Key::ReplyAttachment => "Attachment",
        Key::ActionReply => "Reply",
        Key::PinsToggle => "Pinned messages",
        Key::PinsTitle => "Pinned Messages",
        Key::PinsClose => "Close pinned messages",
        Key::ThreadFollow => "Follow",
        Key::ThreadFollowing => "Following",
        Key::ThreadClose => "Close thread",
        Key::ThreadReplyOne => "1 reply",
        Key::ThreadReplies => "{n} replies",
        Key::ThreadLast => "last {when}",
        Key::ThreadPlaceholder => "Message {name}",
        Key::MessageEdited => "(edited)",
        Key::SendNotSent => "Not sent. {why}",
        Key::SendFailSlowMode => "Slow mode: wait before sending again",
        Key::SendFailRateLimited => "You're sending too fast: try again in a moment",
        Key::SendFailForbidden => "You don't have permission to post here",
        Key::SendFailTimedOut => "You're timed out and can't post right now",
        Key::SendFailNewMember => "New members wait a few minutes before they can post",
        Key::SendFailMentions => "Too many mentions: wait a moment",
        Key::SendFailRejected => "The server rejected this message",
        Key::SendFailUnconfirmed => "Connection problem: delivery not confirmed",
        Key::SendFailRecovered => "Kept from last time: retry when you're ready",
        Key::SendFailExpired => "Too old to send again: copy the text to a new message",
        Key::UploadFailed => "Upload failed",
        Key::UploadCancelled => "Upload cancelled",
        Key::SendRetry => "Retry",
        Key::TagWebhook => "BOT",
        Key::TagWebhookTitle => "Posted by a webhook",
        Key::TagImported => "IMPORTED",
        Key::TagImportedTitle => "Imported from Discord",
        Key::SendDelete => "Delete",
        Key::NewLine => "NEW",
        Key::UnreadSince => "{count} new messages since {time}",
        Key::UnreadSinceOne => "{count} new message since {time}",
        Key::UnreadMany => "{count} new messages",
        Key::UnreadMarkRead => "Mark as read",
        Key::ComposerTooLong => "{count} characters too long.",
        Key::ComposerTooLongOne => "1 character too long.",
        Key::ComposerRoom => "{count} characters left",
        Key::ComposerSlowMode => "Slow mode is on: one message every {seconds}s",
        Key::ToNewest => "Scroll to bottom",
        Key::JumpToPresent => "Jump to Present",
        Key::MenuCreateThread => "Create Thread",
        Key::ThreadCreateTitle => "Create thread",
        Key::ThreadNameLabel => "Thread name",
        Key::ThreadCreateHint => "Starts from {name}'s message. {max} characters max.",
        Key::ThreadCreateSubmit => "Create thread",
        Key::ThreadNameRequired => "Give the thread a name (up to {max} characters)",
        Key::ThreadCreateForbidden => "You can't start a thread here",
        Key::ThreadCreateGone => "That message is no longer available",
        Key::ThreadCreateRateLimited => {
            "You're creating threads too fast. Try again in a few minutes"
        }
        Key::ThreadCreateBadRequest => "Check the thread name, then try again",
        Key::ThreadCreateTimedOut => "The server took too long. Try again in a moment",
        Key::ThreadCreateUnconfirmed => {
            "No answer from the server. Check your connection and try again"
        }
        Key::ThreadCreateOffline => "Not connected",
        Key::ThreadCreateFailed => "Couldn't create the thread",
        Key::ThreadMore => "Thread actions",
        Key::ThreadIn => "in #{channel}",
        Key::ThreadArchived => "Archived",
        Key::ThreadLocked => "Locked",
        Key::ThreadRename => "Rename thread",
        Key::ThreadHideAfter => "Hide after inactivity",
        Key::ThreadHideHour => "1 hour",
        Key::ThreadHideDay => "24 hours",
        Key::ThreadHideDays => "3 days",
        Key::ThreadHideWeek => "1 week",
        Key::ThreadUnfollow => "Unfollow Thread",
        Key::ThreadMoreFollowed => "{n} more",
        Key::ThreadFewerFollowed => "Show fewer",
        Key::ThreadPins => "Pinned messages",
        Key::ThreadArchive => "Archive thread",
        Key::ThreadUnarchive => "Unarchive thread",
        Key::ThreadLock => "Lock thread",
        Key::ThreadUnlock => "Unlock thread",
        Key::ThreadDelete => "Delete thread",
        Key::ThreadDeleteTitle => "Delete thread?",
        Key::ThreadDeleteBody => {
            "\u{201c}{name}\u{201d} and all of its messages will be deleted. This can't be undone."
        }
        Key::ThreadDeleteConfirm => "Delete Thread",
        Key::ThreadComposerLocked => "Thread locked",
        Key::ThreadComposerArchived => "Archived. Sending reopens it.",
        Key::ThreadStarterDeleted => "The original message was deleted",
        Key::ThreadStarterUnavailable => "The original message isn't available",
        Key::ThreadResize => "Resize thread panel",
        Key::ThreadEditForbidden => "You can't change this thread",
        Key::ThreadEditGone => "This thread no longer exists",
        Key::ThreadEditFailed => "Couldn't change the thread",
        Key::PinsUnpin => "Unpin message",
        Key::PinsJump => "Jump",
        Key::PinsEmpty => "This channel doesn't have any pinned messages\u{2026} yet!",
        Key::PinsLoadFailed => "Failed to load pinned messages",
        Key::ActionReact => "React",
        Key::MenuAddReaction => "Add Reaction",
        Key::EmojiSearch => "Search emoji...",
        Key::EmojiEmpty => "No emoji found",
        Key::EmojiRecent => "Recent",
        Key::EmojiSmileys => "Smileys",
        Key::EmojiPeople => "People",
        Key::EmojiNature => "Nature",
        Key::EmojiFood => "Food",
        Key::EmojiTravel => "Travel",
        Key::EmojiActivities => "Activities",
        Key::EmojiObjects => "Objects",
        Key::EmojiSymbols => "Symbols",
        Key::EmojiFlags => "Flags",
        Key::EmojiServer => "Server",
        Key::Reacted => "{names} reacted with {emoji}",
        Key::ReactedOthersOne => "{names} and 1 other reacted with {emoji}",
        Key::ReactedOthers => "{names} and {n} others reacted with {emoji}",
        Key::ListAnd => "{rest} and {last}",
        Key::ReactedYou => "{name} (you)",
        Key::ReactedLoading => "Loading...",
        Key::AcMembersMatching => "Members matching @{query}",
        Key::AcMembers => "Members",
        Key::AcRoles => "Roles",
        Key::AcChannelsMatching => "Channels matching #{query}",
        Key::AcChannels => "Channels",
        Key::AcEmojiMatching => "Emoji matching :{query}",
        Key::AcEveryone => "Notify everyone in this channel",
        Key::AcHere => "Notify everyone online in this channel",
        Key::AcRoleMembersOne => "1 member",
        Key::AcRoleMembers => "{n} members",
        Key::AcHint => "Tab or Enter to pick \u{b7} Up / Down to move \u{b7} Esc to close",
        Key::KindText => "Text",
        Key::KindVoice => "Voice",
        Key::KindAnnouncement => "Announcement",
        Key::KindForum => "Forum",
        Key::PinRow => "{author} pinned {message} to this channel. See all {pins}.",
        Key::PinRowMessage => "a message",
        Key::PinRowPins => "pinned messages",
        Key::ActionEdit => "Edit",
        Key::MenuEdit => "Edit Message",
        Key::EditLabel => "Edit message",
        Key::EditEscapeTo => "escape to",
        Key::EditCancel => "cancel",
        Key::EditSeparator => "\u{2022}",
        Key::EditEnterTo => "enter to",
        Key::EditSave => "save",
        Key::EditFailed => "Couldn't edit the message. Your text is still here.",
        Key::EditUnconfirmed => "The edit was not confirmed. Your text is still here.",
        Key::EditTooLong => "Messages are limited to {max} characters",
        Key::ActionPin => "Pin",
        Key::ActionUnpin => "Unpin",
        Key::ActionDelete => "Delete",
        Key::ActionMore => "More",
        Key::ActionReactWith => "React with {name}",
        Key::MenuCopyId => "Copy Message ID",
        Key::MenuCopyText => "Copy Text",
        Key::MenuCopySelection => "Copy",
        Key::EmojiSkinTone => "Skin tone",
        Key::ComposerEmoji => "Emoji",
        Key::MenuMarkUnread => "Mark Unread",
        Key::MenuCopyMessageLink => "Copy Message Link",
        Key::MenuCopyWebLink => "Copy Link",
        Key::MenuOpenLink => "Open Link",
        Key::MenuKeyDelete => "Del",
        Key::MenuChannel => "Channel",
        Key::MenuMarkRead => "Mark as Read",
        Key::MenuPinToTop => "Pin to Top",
        Key::MenuUnpinFromTop => "Unpin",
        Key::ChannelPinFailed => "Could not pin that channel",
        Key::ChannelUnpinFailed => "Could not unpin that channel",
        Key::ChannelPinFull => "You can't pin more channels. Unpin one first.",
        Key::PinnedGroup => "Pinned",
        Key::MenuMute => "Mute Channel",
        Key::MenuUnmute => "Unmute Channel",
        Key::MenuMuteMinutes => "For {count} Minutes",
        Key::MenuMuteHour => "For 1 Hour",
        Key::MenuMuteHours => "For {count} Hours",
        Key::MenuMuteForever => "Until I turn it back on",
        Key::MenuNotifySettings => "Notification Settings",
        Key::MenuNotifyDefault => "Use Server Default ({level})",
        Key::MenuCopyLink => "Copy Link",
        Key::MenuMarkCategoryRead => "Mark Category as Read",
        Key::MenuExpandCategory => "Expand Category",
        Key::MenuCollapseCategory => "Collapse Category",
        Key::MenuCollapseAll => "Collapse All Categories",
        Key::MenuExpandAll => "Expand All Categories",
        Key::MenuPin => "Pin Message",
        Key::MenuUnpin => "Unpin Message",
        Key::MenuDelete => "Delete Message",
        Key::DeleteTitle => "Delete message?",
        Key::DeleteBody => "This message will be permanently deleted for everyone.",
        Key::DeleteShiftTip => "Tip: hold Shift when you click Delete to skip this.",
        Key::ReplyingTo => "Replying to {username}",
        Key::ReplyPingOn => "@ ON",
        Key::ReplyPingOff => "@ OFF",
        Key::ReplyPingLabel => "Mention the author of the message you reply to",
        Key::ReplyCancel => "Cancel reply",
        Key::DeletePreview => "{author}: {text}",
        Key::ComposerPlaceholderDm => "Message @{name}",
        Key::ComposerPlaceholderGroup => "Message {name}",
        Key::ComposerBusy => "You're sending too fast. Try again in a moment.",
        Key::ComposerNoSession => "Not sent: you are not signed in to this server.",
        Key::ComposerNotSent => "The message could not be sent. Your text is still here.",
        Key::ComposerOutboxFull => {
            "Too many unsent messages. Retry or delete the failed ones first."
        }
        Key::ComposerPlaceholderVoice => "Message {channel}",
        Key::DmTyping => "typing…",
        Key::DmEmpty => "No direct messages yet",
        Key::DmFind => "Find a conversation",
        Key::DmFindNone => "No conversation found",
        Key::DmPinned => "Pinned",
        Key::DmRecent => "Recent",
        Key::DmHasTab => "Has a tab",
        Key::DmLeaveShort => "Leave group",
        Key::DmPin => "Pin Conversation",
        Key::DmUnpin => "Unpin Conversation",
        Key::DmPinFailed => "Could not pin that conversation",
        Key::DmUnpinFailed => "Could not unpin that conversation",
        Key::DmPinFull => "You can't pin more conversations. Unpin one first.",
        Key::DmChats => "Chats",
        Key::DmNoMessages => "No messages yet",
        Key::DmCloseTab => "Close chat",
        Key::DmOpenMain => "Open in the main chat",
        Key::DmMinimise => "Minimise",
        Key::DmCloseThese => "Close these tabs",
        Key::DmHiddenTabs => "More chats",
        Key::DmStart => "This is the start of your conversation with {name}.",
        Key::DmAgoNow => "now",
        Key::DmAgoMinutes => "{n}m",
        Key::DmAgoHours => "{n}h",
        Key::DmAgoDays => "{n}d",
        Key::DmAgoMonths => "{n}mo",
        Key::DmAgoYears => "{n}y",
        Key::DmPeople => "People",
        Key::DmPeopleOnline => "Online {count}",
        Key::DmPeopleAll => "All {count}",
        Key::DmPeopleVoice => "In voice {count}",
        Key::DmPeoplePlaying => "Playing {count}",
        Key::DmPeopleJoin => "Join",
        Key::DmPeopleSearch => "Search people",
        Key::DmPeopleEmpty => "No one to show",
        Key::DmMessage => "Message",
        Key::DmResize => "Resize chat",
        Key::GroupYou => "You",
        Key::GroupUnknownUser => "Unknown user",
        Key::GroupAdd => "{author} added {target} to the group",
        Key::GroupRemove => "{author} removed {target} from the group",
        Key::GroupLeave => "{author} left the group",
        Key::GroupRename => "{author} changed the group name: {name}",
        Key::GroupRenameCleared => "{author} removed the group name",
        Key::GroupIcon => "{author} changed the group icon",
        Key::GroupIconRemoved => "{author} removed the group icon",
        Key::CallRowLive => "{name} started a call",
        Key::CallRowJoin => "Join",
        Key::CallRowSeconds => "{name} started a call that lasted a few seconds",
        Key::CallRowMinute => "{name} started a call that lasted 1 minute",
        Key::CallRowMinutes => "{name} started a call that lasted {count} minutes",
        Key::CallRowMissedSeconds => "You missed a call from {name} that lasted a few seconds",
        Key::CallRowMissedMinute => "You missed a call from {name} that lasted 1 minute",
        Key::CallRowMissedMinutes => "You missed a call from {name} that lasted {count} minutes",
        Key::Welcome0 => "{name} just joined. Say hi!",
        Key::Welcome1 => "Welcome, {name}. We hope you brought snacks.",
        Key::Welcome2 => "{name} just showed up.",
        Key::Welcome3 => "Everyone welcome {name}!",
        Key::Welcome4 => "Glad you're here, {name}.",
        Key::Wave => "👋 Wave to say hi!",
        Key::Waved => "👋 Waved",
        Key::MessagesLoadFailed => "Couldn't load messages",
        Key::MessagesRetry => "Retry",
        Key::DmHeadingMembers => "{n} members: {names}",
        Key::GroupPanelLabel => "Group members",
        Key::GroupMembersHeading => "Members: {count}",
        Key::GroupAddPeople => "Add People",
        Key::GroupSelf => "{name} (you)",
        Key::GroupOwnerBadge => "Group owner",
        Key::GroupMoreActions => "Actions for {name}",
        Key::GroupRemoveMember => "Remove From Group",
        Key::GroupMakeOwner => "Make Group Owner",
        Key::GroupRemoveTitle => "Remove {name} from the group?",
        Key::GroupRemoveBody => {
            "{name} will be removed from {group} and won't be able to rejoin unless someone adds them back."
        }
        Key::GroupRemoveConfirm => "Remove",
        Key::GroupOwnerTitle => "Make {name} the group owner?",
        Key::GroupOwnerBody => {
            "{name} will be able to remove people and hand the group on. You will no longer be the owner."
        }
        Key::GroupOwnerConfirm => "Make Owner",
        Key::GroupErrFull => "This group is full",
        Key::GroupErrCantAdd => "You can't add that person",
        Key::GroupErrCantAddMissing => "That person can't be added",
        Key::GroupErrNotOwner => "Only the group owner can do that",
        Key::GroupErrNotInGroup => "That person isn't in this group anymore",
        Key::GroupErrTimedOut => "You're timed out and can't change this group right now",
        Key::GroupErrGeneric => "Something went wrong. Try again.",
        Key::DmRenameGroup => "Rename Group",
        Key::DmRenameHint => "Leave it empty to go back to listing the members.",
        Key::DmGroupNamePlaceholder => "Group name",
        Key::DmRenameFailed => "Failed to rename group",
        Key::DmRenameSave => "Save",
        Key::LimitLineHint => "Up to {max} characters, on one line.",
        Key::LimitGroupNameTooLong => "Group name must be at most {max} characters.",
        Key::DmLeaveGroup => "Leave Group",
        Key::DmCloseDm => "Close DM",
        Key::DmLeaveTitle => "Leave this group?",
        Key::DmLeaveBody => "You leave {name}. You won't be able to rejoin this group.",
        Key::DmLeaveBodyRejoin => {
            "You leave {name}. You won't be able to rejoin unless someone adds you back."
        }
        Key::DmLeaveFailed => "Could not leave that conversation",
        Key::PickerAddTitle => "Add People",
        Key::PickerAddHint => "Select up to {max} more people to add to this group",
        Key::PickerAdd => "Add",
        Key::PickerSearch => "Search for people",
        Key::PickerRemoveChip => "Remove {name}",
        Key::PickerNoMatches => "No one matches",
        Key::DmNew => "New DM",
        Key::PickerTitle => "New Direct Message",
        Key::PickerGroupHint => "Select one member for a DM, or up to {max} for a group",
        Key::PickerGroupNamePlaceholder => "Group name (optional)",
        Key::PickerCreate => "Create DM",
        Key::PickerCreateGroup => "Create Group DM ({count})",
        Key::DmGroupRefused => {
            "One of these people can't be added right now. A pending message request can cause this."
        }
        Key::DmCreateGroupFailed => "Failed to create group DM",
        Key::DmRequestsTab => "Requests",
        Key::RequestsHelp => {
            "Accept trusts the sender on this server and opens your conversation with them. Ignore and Delete remove the request without telling the sender."
        }
        Key::RequestsLoading => "Loading message requests…",
        Key::RequestsUnavailable => {
            "Message requests couldn't be loaded. Try again, or they load again when you reconnect."
        }
        Key::RequestsRetry => "Retry",
        Key::RequestsReconnecting => "Reconnecting. This list may be out of date.",
        Key::RequestAccepted => "Accepted {name}'s request. Opening your conversation…",
        Key::RequestIgnored => "Ignored {name}'s request.",
        Key::RequestDeleted => "Deleted {name}'s request.",
        Key::RequestBlocked => "Blocked {name} and removed their request.",
        Key::RequestsIntro => {
            "First messages from people you haven't accepted yet. They are shown as plain text: links, images and attachments are not loaded."
        }
        Key::RequestsEmpty => "No pending message requests.",
        Key::RequestNoText => "This message has no text to preview.",
        Key::RequestUnknownSender => "Unknown user",
        Key::RequestAccept => "Accept",
        Key::RequestIgnore => "Ignore",
        Key::RequestDelete => "Delete…",
        Key::RequestBlock => "Block…",
        Key::RequestAccepting => "Accepting…",
        Key::RequestIgnoring => "Ignoring…",
        Key::RequestDeleting => "Deleting…",
        Key::RequestBlocking => "Blocking…",
        Key::RequestStale => {
            "{name}'s request was already handled, perhaps on another device. The list was refreshed."
        }
        Key::RequestFailed => {
            "Your choice for {name}'s request didn't go through. Check your connection and try again."
        }
        Key::RequestDeleteTitle => "Delete this request?",
        Key::RequestDeleteBody => {
            "The request from {name} is removed from your inbox. {name} is not told."
        }
        Key::RequestDeleteConfirm => "Delete request",
        Key::RequestBlockTitle => "Block {name}?",
        Key::RequestBlockBody => {
            "{name} can no longer message you on this server, and this request is removed. They are not told now, but if they message you again they will see it wasn't sent. You can unblock them later."
        }
        Key::RequestBlockConfirm => "Block",
        Key::AttachFile => "Attach file",
        Key::AttachUnavailable => "File uploads not available",
        Key::AttachServerDisabled => "Uploads are disabled on this server",
        Key::AttachNotAllowed => "You can't attach files in this channel",
        Key::AttachRemove => "Remove attachment {filename}",
        Key::AttachMarkSpoiler => "Mark as spoiler",
        Key::AttachDismiss => "Dismiss",
        Key::AttachRemoveFile => "Remove",
        Key::ComposerWithFiles => "Add a message (Enter sends when uploads finish)",
        Key::DropToUpload => "Drop to upload to {target}",
        Key::DropLimits => "Up to {max} files, {limit} MB each on this server",
        Key::UploadTooLarge => "File too large: {filename} exceeds {limit} MB limit",
        Key::UploadTypeBlocked => {
            "{filename} can't be uploaded: this server doesn't allow .{ext} files"
        }
        Key::UploadTypeNotAccepted => {
            "{filename} can't be uploaded: this server only accepts certain file types"
        }
        Key::UploadTooMany => "You can attach at most {max} files to a message",
        Key::UploadFailedDetail => "Upload failed: {detail}",
        Key::UploadNotAttached => {
            "Some files weren't sent \u{2014} send again to attach them, or remove them"
        }
        Key::UploadQuotaFull => "Your storage is full \u{2014} delete files or ask a server admin.",
        Key::UploadLowDisk => "The server is low on disk space \u{2014} try again later.",
        Key::UploadNotStored => "The server could not store that. Try again.",
        Key::UploadTimedOut => {
            "The upload took too long for this connection. Try a smaller file or a faster network."
        }
        Key::UploadServerUnavailable => "The server is temporarily unavailable. Try again.",
        Key::UploadSessionExpired => "Your session has expired \u{2014} sign in again.",
        Key::UploadNoConnection => "Connection problem",
        Key::UploadUnreadable => "The file could not be read.",
        Key::UploadCancel => "Cancel upload",
        Key::UploadRetry => "Retry",
        Key::UploadingOne => "Uploading 1 file",
        Key::UploadingMany => "Uploading {count} files",
        Key::BrandTagline => "Self-hosted chat \u{2014} Your server, your rules",
    }
}

/// UI text: a key and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    key: Key,
    args: Vec<(&'static str, SharedString)>,
}

/// How long a server keeps messages: `0` days is until they are deleted.
#[must_use]
pub fn retention_text(days: u32) -> Text {
    match days {
        0 => Text::new(Key::RetentionKept),
        1 => Text::new(Key::RetentionDay),
        n => Text::new(Key::RetentionDays).arg("days", n.to_string()),
    }
}

/// A time label in words ("Today at 14:34").
pub fn time_text(label: owncord_viewmodel::TimeLabel) -> SharedString {
    use owncord_viewmodel::TimeLabel;
    match label {
        TimeLabel::Today(time) => Text::new(Key::DateToday).arg("time", time).resolve(),
        TimeLabel::Yesterday(time) => Text::new(Key::DateYesterday).arg("time", time).resolve(),
        TimeLabel::Other(s) => s.into(),
    }
}

/// A signed-in device's name ("Chrome on Windows").
pub fn device_text(label: owncord_viewmodel::DeviceLabel) -> SharedString {
    use owncord_viewmodel::DeviceLabel;
    match label {
        DeviceLabel::Desktop => Text::new(Key::AccountSignedInDesktop).resolve(),
        DeviceLabel::Browser { browser, os: None } => browser.into(),
        DeviceLabel::Browser {
            browser,
            os: Some(os),
        } => Text::new(Key::AccountSignedInBrowser)
            .arg("browser", browser)
            .arg("os", os)
            .resolve(),
        DeviceLabel::Unknown => Text::new(Key::AccountSignedInUnknown).resolve(),
    }
}

impl From<Key> for Text {
    fn from(key: Key) -> Self {
        Self::new(key)
    }
}

impl Text {
    /// Text for `key` without arguments.
    pub fn new(key: Key) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }

    /// Adds the argument `{name}`.
    #[must_use]
    pub fn arg(mut self, name: &'static str, value: impl Into<SharedString>) -> Self {
        self.args.push((name, value.into()));
        self
    }

    /// The key.
    pub fn key(&self) -> Key {
        self.key
    }

    /// The text in the current language.
    pub fn resolve(&self) -> SharedString {
        let template = english(self.key);
        if self.args.is_empty() {
            return SharedString::new_static(template);
        }
        let mut out = String::with_capacity(template.len() + 16);
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let (head, tail) = rest.split_at(open);
            out.push_str(head);
            match tail.find('}') {
                Some(close) => {
                    let name = tail.get(1..close).unwrap_or("");
                    match self.args.iter().find(|(n, _)| *n == name) {
                        Some((_, v)) => out.push_str(v),
                        None => out.push_str(tail.get(..=close).unwrap_or("")),
                    }
                    rest = tail.get(close + 1..).unwrap_or("");
                }
                None => {
                    out.push_str(tail);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        SharedString::from(out)
    }
}

/// User content (names, messages, server text): shown as given, never
/// looked up. Kept apart from [`Text`] so neither stands in for the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserText(pub SharedString);

impl UserText {
    /// Wraps user content.
    pub fn new(s: impl Into<SharedString>) -> Self {
        Self(s.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_substituted() {
        let t = Text::new(Key::ComposerPlaceholder).arg("channel", "general");
        assert_eq!(t.resolve().as_ref(), "Message #general");
        let t = Text::new(Key::DateToday).arg("time", "18:02");
        assert_eq!(t.resolve().as_ref(), "Today at 18:02");
        // A missing argument keeps its placeholder rather than vanishing.
        let t = Text::new(Key::ComposerPlaceholder).arg("other", "x");
        assert_eq!(t.resolve().as_ref(), "Message #{channel}");
        assert_eq!(Text::new(Key::Direct).resolve().as_ref(), "Direct");
    }
}
