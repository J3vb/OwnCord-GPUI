//! The settings window: appearance, accessibility, text and images, notifications, advanced.

keys! {
    /// Appearance settings.
    AppearancePreview = "Preview";
    /// Appearance settings.
    AppearanceSampleOne = "Anyone up for a game night later?";
    /// Appearance settings.
    AppearanceSampleTwo = "Yes! Details on https://games.example/friday";
    /// Appearance settings.
    AppearanceSampleThree = "I will bring the snacks.";
    /// Appearance settings.
    AppearanceAccent = "Accent color";
    /// Appearance settings.
    AppearanceAccentDesc = "Custom colors may reduce readability; text and focus indicators fall back to a readable color when needed, and High contrast restores tested colors.";
    /// Appearance settings.
    AppearanceAccentTheme = "The theme's own colour";
    /// Appearance settings.
    AppearanceAccentHex = "Theme colour";
    /// "Clear search".
    SettingsSearchClear = "Clear search";
    /// The colour field's button: "Mix a colour".
    ColorMix = "Mix a colour";
    /// Under a colour field that holds something else.
    ColorWrong = "Six digits, such as #ff7a45";
    /// "Hue".
    ColorHue = "Hue";
    /// "Saturation".
    ColorSaturation = "Saturation";
    /// "Lightness".
    ColorLightness = "Lightness";
    /// Appearance settings.
    AppearanceTextSize = "Text & size";
    /// Appearance settings.
    AppearanceFontSize = "Font size";
    /// Appearance settings.
    AppearanceZoom = "Zoom level";
    /// Appearance settings.
    AppearanceZoomDesc = "Makes everything in the window larger or smaller";
    /// Appearance settings.
    AppearanceZoomReset = "Reset";
    /// Appearance settings.
    AppearanceDensity = "Chat density";
    /// Appearance settings.
    AppearanceDensityDesc =
        "Log puts the time, name and message on one line. Compact mode is here too.";
    /// Appearance settings.
    AppearanceTime = "Layout, date & time";
    /// Appearance settings.
    AppearanceClock = "Time format";
    /// Appearance settings.
    AppearanceClockDesc = "Choose 12-hour or 24-hour clocks for timestamps";
    /// Appearance settings.
    AppearanceClock12 = "12-hour";
    /// Appearance settings.
    AppearanceClock24 = "24-hour";
    /// Appearance settings.
    AppearanceDate = "Date format";
    /// Appearance settings.
    AppearanceDateDesc = "Auto follows your region";
    /// Appearance settings.
    AppearanceDateMdy = "MM/DD/YYYY";
    /// Appearance settings.
    AppearanceDateDmy = "DD/MM/YYYY";
    /// Appearance settings.
    AppearanceDateYmd = "YYYY-MM-DD";
    /// The clock or the date as the region writes it.
    AppearanceAuto = "Auto";
    /// Appearance settings.
    AppearanceCosy = "Cosy";
    /// Appearance settings.
    AppearanceCompact = "Compact";
    /// Appearance settings.
    AppearanceLog = "Log";
    /// Appearance settings.
    AccessTextSize = "Text size";
    /// Appearance settings.
    AccessTextSizeDesc = "Change it in Settings > Appearance";
    /// Appearance settings.
    SettingPixels = "{value} px";
    /// Accessibility settings.
    AccessMotion = "Motion";
    /// Accessibility settings.
    AccessReadability = "Readability";
    /// Accessibility settings.
    AccessColours = "Colours";
    /// Accessibility settings.
    AccessChat = "Chat";
    /// Text & images settings.
    ImagesMedia = "Links & media";
    /// Text & images settings.
    ImagesLinkPreview = "Link preview";
    /// Text & images settings.
    ImagesLinkPreviewDesc =
        "Shows a card for websites shared in chat. A server that builds these cards fetches each link once, so your PC does not contact the site.";
    /// Text & images settings.
    ImagesEmbeds = "Show video cards";
    /// Text & images settings.
    ImagesEmbedsDesc = "Shows a video card for YouTube links";
    /// Text & images settings.
    ImagesInline = "Show linked pictures";
    /// Text & images settings.
    ImagesInlineDesc = "Shows linked pictures and GIFs in the chat";
    /// Text & images settings.
    ImagesAnimate = "Animate GIFs";
    /// Text & images settings.
    ImagesAnimateDesc =
        "Plays GIFs and stickers while they are on screen. When off, they play while you point at them.";
    /// Text & images settings.
    ImagesAnimateEmoji = "Animate emoji";
    /// Text & images settings.
    ImagesAnimateEmojiDesc =
        "Plays a server's animated emoji. When off, they show their first frame.";
    /// Text & images settings.
    ImagesSendGifs = "Send GIFs right away";
    /// Text & images settings.
    ImagesSendGifsDesc =
        "Sends a GIF as soon as you pick it. When off, it waits in the message box so you can add text.";
    /// Text & images settings: the heading over the button switches.
    ImagesChatBar = "Chat bar buttons";
    /// Text & images settings.
    ImagesEmojiButton = "Show emoji button";
    /// Text & images settings.
    ImagesStickerButton = "Show stickers in the + menu";
    /// Text & images settings.
    ImagesGifButton = "Show GIF button";
    /// Text & images settings.
    ImagesGifButtonDesc = "Ctrl+G still opens the picker";
    /// Text & images settings.
    ImagesPollButton = "Show polls in the + menu";
    /// Text & images settings.
    ImagesVoiceButton = "Show voice message button";
    /// Text & images settings.
    ImagesReset = "Reset external content consent";
    /// Text & images settings.
    ImagesResetDesc = "Asks again before your PC loads link previews and pictures from other sites";
    /// Text & images settings.
    ImagesResetButton = "Reset";
    /// Text & images settings.
    ImagesResetDone = "Done. Content from other sites asks again.";
    /// Text & images settings: a section and its row.
    TrustedSites = "Trusted sites";
    /// Text & images settings.
    TrustedSitesDesc = "Named links to these sites open without asking first";
    /// Text & images settings: no site is trusted.
    TrustedSitesEmpty = "No trusted sites yet. You can add one when a link asks before it opens.";
    /// Text & images settings: beside a trusted site.
    TrustedSitesRemove = "Remove";
    /// Privacy & safety settings: the servers whose certificate the user
    /// trusts.
    TrustedServers = "Trusted servers";
    /// Beside a server the user removed.
    TrustedServerGone = "No longer in your list";
    /// The button beside each.
    TrustedServerForget = "Forget";
    /// Asks before that.
    TrustedServerTitle = "Forget this certificate?";
    /// Under it.
    TrustedServerBody = "The app asks you again whether you trust the certificate of {address}: at once if you are connected, or else the next time. Do this only when you are not sure you accepted the right one.";
    /// Accessibility settings.
    AccessReduceMotion = "Reduce motion";
    /// Accessibility settings.
    AccessReduceMotionDesc = "Turns animations and transitions off";
    /// Accessibility settings.
    AccessSyncMotion = "Sync with the system";
    /// Accessibility settings.
    AccessSyncMotionAsking = "Follow your system setting. It is asking for less motion right now.";
    /// Accessibility settings.
    AccessSyncMotionNotAsking =
        "Follow your system setting. It is not asking for less motion right now.";
    /// Accessibility settings.
    AccessSyncMotionOff = "Follow your system setting when it asks for less motion.";
    /// Accessibility settings.
    AccessHighContrast = "High contrast";
    /// Accessibility settings.
    AccessHighContrastDesc = "Stronger text colours for better readability";
    /// Accessibility settings.
    AccessLargeFont = "Large font";
    /// Accessibility settings.
    AccessLargeFontDesc = "Larger text throughout the app";
    /// Accessibility settings.
    AccessUnderline = "Always underline links";
    /// Accessibility settings.
    AccessUnderlineDesc = "Underlines links in messages";
    /// Accessibility settings.
    AccessSaturation = "Saturation";
    /// Accessibility settings.
    AccessSaturationDesc =
        "How vivid coloured names and the main buttons are. Pictures and video do not change.";
    /// Accessibility settings.
    AccessRoleColours = "Role colours";
    /// Accessibility settings.
    AccessRoleColoursDesc = "Shows names in the colour of their role";
    /// Accessibility settings.
    SettingPercent = "{value}%";
    /// "Settings".
    Settings = "Settings";
    /// "User" (settings breadcrumb).
    SettingsCrumbUser = "User";
    /// "App" (settings breadcrumb).
    SettingsCrumbApp = "App";
    /// "User settings" (nav heading).
    SettingsUserHeading = "User settings";
    /// "App settings" (nav heading).
    SettingsAppHeading = "App settings";
    /// "Search settings".
    SettingsSearch = "Search settings";
    /// No tab matches the search.
    SettingsNoMatch = "No settings match";
    /// "Close settings".
    SettingsClose = "Close settings";
    /// "Version {version}".
    SettingsVersion = "Version {version}";
    /// Settings tab.
    TabAccount = "Account";
    /// Settings tab.
    TabPrivacySafety = "Privacy & safety";
    /// Settings tab.
    TabMyUploads = "My uploads";
    /// The heading over the user's files.
    UploadsHeading = "Your files";
    /// What the page is for.
    UploadsIntro =
        "Files you've uploaded across all channels and DMs. Remove one to free up space.";
    /// How much the files take.
    UploadsUsed = "{used} used of {quota}";
    /// How much the files take on a server without a limit.
    UploadsUsedNoLimit = "{used} used, no limit";
    /// Sorts the files by date.
    UploadsNewest = "Newest";
    /// Sorts the files by size.
    UploadsLargest = "Largest";
    /// The search field's placeholder.
    UploadsSearch = "Search file names";
    /// A page is on its way.
    UploadsLoading = "Loading your uploads…";
    /// A page did not come.
    UploadsLoadFailed = "Couldn't load your uploads.";
    /// Asks for the page again.
    UploadsRetry = "Retry";
    /// Asks for the next page.
    UploadsLoadMore = "Load more";
    /// The user has no files.
    UploadsEmpty = "You haven't uploaded any files yet.";
    /// The search found no files.
    UploadsNoMatch = "No uploads match your search.";
    /// The file is in a direct message.
    UploadsInDm = "DM with {name}";
    /// The file is in a channel the user does not see.
    UploadsNoChannel = "Unavailable channel";
    /// The file was never sent.
    UploadsPending = "Not sent";
    /// The file is the profile picture.
    UploadsAvatar = "Profile picture";
    /// The file is the profile banner.
    UploadsBanner = "Profile banner";
    /// The file is a group's icon.
    UploadsGroupIcon = "Group icon";
    /// The message with the file is deleted.
    UploadsDeleted = "Deleted message";
    /// Removes the file.
    UploadsRemove = "Remove";
    /// The file is being removed.
    UploadsRemoving = "Removing…";
    /// Title of the question before a file goes.
    UploadsRemoveTitle = "Remove this file?";
    /// What removing does.
    UploadsRemoveBody =
        "{name} will be deleted for good and its {size} freed. If it was sent in a message, it disappears from that message for everyone.";
    /// The file was not removed.
    UploadsRemoveFailed = "Couldn't remove the file. Try again.";
    /// A picture in use cannot go.
    UploadsInUse =
        "This file is in use as a profile picture, banner or group icon. Change that first.";
    /// Settings tab.
    TabAppearance = "Appearance";
    /// Settings tab.
    TabAccessibility = "Accessibility";
    /// Settings tab.
    TabVoiceVideo = "Voice & video";
    /// Settings tab.
    TabTextImages = "Text & images";
    /// Settings tab.
    TabNotifications = "Notifications";
    /// Settings tab.
    TabKeybinds = "Keybinds";
    /// Settings tab.
    TabStreamerMode = "Streamer mode";
    /// Settings tab.
    TabAdvanced = "Advanced";
    /// Settings tab.
    TabLogs = "Diagnostics & logs";
    /// Settings tab.
    TabAbout = "About";
    /// Voice & video section.
    SettingsDevices = "Devices";
    /// "Theme".
    SettingsTheme = "Theme";
    /// Notifications section heading.
    SettingsNotificationsHeading = "Alerts";
    /// Which messages alert you.
    SettingsLevel = "Notification level";
    /// Its description.
    SettingsLevelDesc = "Which messages alert you";
    /// "Level for {server}".
    SettingsServerLevel = "Level for {server}";
    /// Its description.
    SettingsServerLevelDesc = "Only for this server";
    /// Every message alerts.
    NotifyLevelAll = "All messages";
    /// Only mentions alert.
    NotifyLevelMentions = "Only @mentions";
    /// Nothing alerts.
    NotifyLevelNothing = "Nothing";
    /// A server without a level of its own.
    NotifyFollowGlobal = "Follow global setting";
    /// The same, while the server admin's "{level}" counts.
    NotifyFollowServer = "Use server default ({level})";
    /// The Notifications page's channels section.
    SettingsChannelsHeading = "Channels";
    /// The list of muted channels.
    SettingsMutedChannels = "Muted channels";
    /// What a mute does.
    SettingsMutedChannelsDesc = "A muted channel only alerts you when a message mentions you";
    /// No channel is muted.
    SettingsMutedChannelsEmpty = "Nothing is muted.";
    /// Ends a mute.
    SettingsUnmute = "Unmute";
    /// "Until {time}": the end of a mute, today.
    NotifyMutedUntil = "Until {time}";
    /// The same on another day.
    NotifyMutedUntilDate = "Until {date}, {time}";
    /// A listed channel that is gone, by its number.
    NotifyUnknownChannel = "Channel {id}";
    /// The list of channels with their own level.
    SettingsChannelLevels = "Channel notification overrides";
    /// What such a level does.
    SettingsChannelLevelsDesc = "Channels with their own level, whatever the server level is";
    /// No channel has one.
    SettingsChannelLevelsEmpty = "No channel has its own level.";
    /// Takes a channel's own level away.
    SettingsLevelReset = "Reset";
    /// Desktop notifications switch.
    SettingsDesktopNotifications = "Desktop notifications";
    /// Its description.
    SettingsDesktopNotificationsDesc =
        "A popup for messages and mentions while the app is not in front";
    /// Whether the system lets the app show notifications.
    SettingsPermission = "System notification permission";
    /// It does.
    SettingsPermissionAllowed = "Allowed";
    /// It does not.
    SettingsPermissionBlocked = "Blocked";
    /// What to do about it.
    SettingsPermissionBlockedDesc = "Allow OwnCord in your system settings.";
    /// Opens the system's settings.
    SettingsPermissionAllow = "Allow notifications";
    /// The popup switch's description while the system blocks them.
    SettingsDesktopNotificationsBlocked = "Blocked by your system. Allow notifications above.";
    /// Unread badge switch.
    SettingsUnreadBadge = "Unread badge";
    /// Its description.
    SettingsUnreadBadgeDesc = "The unread count on the taskbar button and the tray icon";
    /// Flash taskbar switch.
    SettingsFlashTaskbar = "Flash taskbar";
    /// Its description.
    SettingsFlashTaskbarDesc =
        "The taskbar button lights up for messages while the app is not in front";
    /// Suppress @everyone and @here switch.
    SettingsSuppressEveryone = "Suppress @everyone and @here";
    /// Its description.
    SettingsSuppressEveryoneDesc = "Messages that name you still alert you";
    /// The Notifications page's sounds section.
    SettingsSoundsHeading = "Sounds";
    /// The app sounds' volume.
    SettingsSoundVolume = "App sounds volume";
    /// Which set of sounds plays.
    SettingsSoundStyle = "Sound style";
    /// The musical set.
    SettingsSoundModern = "Modern";
    /// The plain set.
    SettingsSoundClassic = "Classic";
    /// Over the sound tiles.
    SettingsSoundTiles = "Play a sound for";
    /// How the tiles work.
    SettingsSoundTilesDesc = "Click to turn one on or off, the arrow plays it";
    /// The message sound's tile.
    SettingsSoundMessage = "Messages";
    /// The mention sound's tile.
    SettingsSoundMention = "Mentions";
    /// The tile of a call that rings.
    SettingsSoundRing = "Someone calls you";
    /// The tile of the user's own call ringing at the others.
    SettingsSoundRingback = "Calling someone";
    /// The tile of joins, leaves and moves.
    SettingsSoundJoinLeave = "Join and leave";
    /// The tile of mute and deafen.
    SettingsSoundMuteDeafen = "Mute and deafen";
    /// The tile of shared screens, and of who watches the user's own.
    SettingsSoundStream = "Shared screens";
    /// The tile of a call dropping and coming back.
    SettingsSoundConnection = "Connection";
    /// "Play" (a tile's arrow).
    SettingsSoundPlay = "Play";
    /// "Stop" (the same, while it plays).
    SettingsSoundStop = "Stop";
    /// A switch's on segment.
    SettingOn = "On";
    /// A switch's off segment.
    SettingOff = "Off";
    /// "Dark".
    ThemeDark = "Dark";
    /// "Neon glow".
    ThemeNeonGlow = "Neon glow";
    /// "Midnight".
    ThemeMidnight = "Midnight";
    /// "Gunmetal".
    ThemeGunmetal = "Gunmetal";
    /// "Light".
    ThemeLight = "Light";
    /// "Match my PC".
    ThemeSystem = "Match my PC";
    /// "Input device".
    SettingsInputDevice = "Input device";
    /// "Output device".
    SettingsOutputDevice = "Output device";
    /// Slider: how loud the microphone goes out.
    SettingsInputVolume = "Input volume";
    /// Slider: how loud a call plays here.
    SettingsOutputVolume = "Output volume";
    /// The OS default device.
    SettingsDeviceDefault = "System default";
    /// A saved device whose name is not known.
    SettingsDevicePicked = "Your device";
    /// The same with the device it is now ({name}).
    SettingsDeviceDefaultNamed = "System default ({name})";
    /// One of several devices with one name ({name}, {n}).
    DeviceNumbered = "{name} ({n})";
    /// A saved device that is not plugged in ({name}).
    SettingsDeviceMissing = "{name} (not connected)";
    /// Advanced section.
    AdvancedGeneral = "General";
    /// Row label.
    DeveloperMode = "Developer mode";
    /// What Developer mode adds.
    DeveloperModeDesc =
        "Adds Copy message ID, Copy user ID and Copy channel ID to right-click menus";
    /// Row label.
    LaunchAtLogin = "Launch on login";
    /// What Launch on login does.
    LaunchAtLoginDesc = "Start OwnCord automatically when you sign in to your PC";
    /// In its place when the change did not work.
    LaunchAtLoginFailed = "Couldn't change launch on login. Your system refused the change.";
    /// Row label.
    StartMinimized = "Start minimised";
    /// What Start minimised does.
    StartMinimizedDesc = "When OwnCord starts at login, keep the window hidden in the tray";
    /// Row label.
    CloseToTray = "Close to tray";
    /// What Close to tray does.
    CloseToTrayDesc =
        "Closing the window keeps OwnCord running in the tray, if your desktop shows one. Quit from the tray menu.";
    /// Advanced section.
    StorageHeading = "Storage & cache";
    /// Row label.
    ClearImages = "Clear image cache";
    /// What Clear image cache does.
    ClearImagesDesc =
        "Remove cached images, link previews and opened videos. They will be re-downloaded as needed.";
    /// Row label.
    ClearLogs = "Clear log files";
    /// What Clear log files does.
    ClearLogsDesc = "Remove the log files and the event log from this PC.";
    /// Row label.
    ClearAll = "Clear all cache & restart";
    /// What Clear all cache & restart does.
    ClearAllDesc =
        "Remove cached images, opened videos and logs, and restart the app. Settings go back to their defaults. Your servers, sign-ins, drafts, theme, push to talk, notification levels, muted channels, volumes per person and the choice about updates are kept.";
    /// The button of Clear all cache & restart.
    CacheClearRestart = "Clear & restart";
    /// That button after the first click.
    CacheClearConfirm = "Click again to confirm";
    /// The clear button.
    CacheClear = "Clear";
    /// The clear button while it runs.
    CacheClearing = "Clearing\u{2026}";
    /// The clear button after it worked.
    CacheCleared = "Cleared!";
    /// The clear button after a file could not be removed.
    CacheClearFailed = "Couldn't clear. Try again.";
}
