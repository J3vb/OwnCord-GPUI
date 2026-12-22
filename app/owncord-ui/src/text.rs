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
    /// "In a voice channel" (the speaker icon's tooltip).
    MemberInVoice,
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
    /// The OS default device.
    SettingsDeviceDefault,
    /// A saved device that is not plugged in ({name}).
    SettingsDeviceMissing,
    /// When a device change takes effect.
    SettingsDevicesNextCall,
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
    /// The deafen button under a moderator's deafen.
    DeafenedByModerator,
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
    /// "Close".
    Close,
    /// "Dismiss notification" (a toast's close button).
    ToastDismiss,
    /// "Copied" (a message's text).
    ToastCopied,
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
    /// "sent an attachment" (notification body).
    NoticeAttachmentOne,
    /// "sent {count} attachments" (notification body).
    NoticeAttachmentOther,
    /// "OwnCord" (notification title in streamer mode).
    NoticeStreamerTitle,
    /// "Image unavailable": a picture that did not load.
    ImageUnavailable,
    /// "Retry image": loads a failed picture again.
    RetryImage,
    /// "Download" (a file card's button and name, UI-19).
    Download,
    /// "Downloading {percent}%".
    Downloading,
    /// "Download failed".
    DownloadFailed,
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
    /// A pin card's Unpin.
    PinsUnpin,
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
    /// The message menu's Copy Text.
    MenuCopyText,
    /// The channel menu's heading, before the channel's name.
    MenuChannel,
    /// The channel menu's entry that reads the channel.
    MenuMarkRead,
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
    /// The second line of a DM tab while someone types.
    DmTyping,
    /// The Direct panel with no conversation.
    DmEmpty,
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
        Key::SearchSortNewest => "Newest",
        Key::SearchSortBest => "Best",
        Key::SearchRemoveFilter => "Remove filter",
        Key::SearchCountOne => "1 result",
        Key::SearchCount => "{count} results",
        Key::SearchCountMore => "{count}+ results",
        Key::SearchGroupHeader => "# {name} \u{b7} {count}",
        Key::SearchInThread => "in thread {name}",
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
        Key::MemberInVoice => "In a voice channel",
        Key::TypingOne => "{name} is typing...",
        Key::TypingTwo => "{first} and {second} are typing...",
        Key::TypingThree => "{first}, {second}, and {third} are typing...",
        Key::TypingMany => "Several people are typing...",
        Key::TypingSomeone => "Someone",
        Key::Mute => "Mute",
        Key::Deafen => "Deafen",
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
        Key::SettingsSoundJoinLeave => "Join and leave",
        Key::SettingsSoundMuteDeafen => "Mute and deafen",
        Key::SettingsSoundConnection => "Connection",
        Key::SettingsSoundPlay => "Play",
        Key::SettingsSoundStop => "Stop",
        Key::SettingOn => "On",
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
        Key::SettingsDeviceDefault => "System default",
        Key::SettingsDeviceMissing => "{name} (not connected)",
        Key::SettingsDevicesNextCall => "A change applies from the next call you join.",
        Key::KeybindsNavigation => "Navigation",
        Key::KeybindsMessages => "Messages",
        Key::KeybindsQuickSwitcher => "Quick switcher",
        Key::KeybindsNextChannel => "Previous / next channel",
        Key::KeybindsCloseOverlay => "Close overlay / cancel",
        Key::KeybindsEditLast => "Edit last message",
        Key::KeybindsEditLastNote => "In an empty message box.",
        Key::SettingsAboutApp => "OwnCord desktop",
        Key::SettingsAboutVersion => "Version",
        Key::SettingsAboutLicence => "Licence",
        Key::SettingsAboutLicenceValue => "AGPL-3.0",
        Key::Unmute => "Unmute",
        Key::Undeafen => "Undeafen",
        Key::MutedByModerator => "You were muted by a moderator",
        Key::DeafenedByModerator => "You were deafened by a moderator",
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
        Key::VoiceSecured => "Secured",
        Key::VoiceSecuredTooltip => "End-to-end encrypted",
        Key::VoicePing => "{ms} ms",
        Key::VoiceCamera => "Camera",
        Key::VoiceScreenShare => "Screenshare",
        Key::VoiceMusic => "Share music",
        Key::VoiceLeave => "Disconnect",
        Key::VoiceNotAvailable => "Not available yet",
        Key::VoiceUnknownMember => "Unknown member",
        Key::Close => "Close",
        Key::ToastDismiss => "Dismiss notification",
        Key::ToastCopied => "Copied",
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
        Key::NoticeAttachmentOne => "sent an attachment",
        Key::NoticeAttachmentOther => "sent {count} attachments",
        Key::NoticeStreamerTitle => "OwnCord",
        Key::ImageUnavailable => "Image unavailable",
        Key::RetryImage => "Retry image",
        Key::Download => "Download",
        Key::Downloading => "Downloading {percent}%",
        Key::DownloadFailed => "Download failed",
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
        Key::NoticeOpen => "Open",
        Key::TotpBack => "Back to sign in",
        Key::CertCopy => "Copy",
        Key::MentionUnknownUser => "@unknown-user",
        Key::MentionDeletedRole => "@deleted-role",
        Key::CodeCopy => "Copy",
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
        Key::PinsUnpin => "Unpin message",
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
        Key::EditTooLong => "Messages are limited to {max} characters",
        Key::ActionPin => "Pin",
        Key::ActionUnpin => "Unpin",
        Key::ActionDelete => "Delete",
        Key::ActionMore => "More",
        Key::ActionReactWith => "React with {name}",
        Key::MenuCopyText => "Copy Text",
        Key::MenuChannel => "Channel",
        Key::MenuMarkRead => "Mark as Read",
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
        Key::DmTyping => "typing…",
        Key::DmEmpty => "No direct messages yet",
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
