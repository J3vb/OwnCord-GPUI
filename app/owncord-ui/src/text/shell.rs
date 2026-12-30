//! The window around the chat: connection state, status, toasts, tray and notices.

keys! {
    /// "Connection lost. Retrying in {seconds} s.".
    OfflineRetryIn = "Connection lost. Retrying in {seconds} s.";
    /// "Connection lost. Reconnecting…".
    OfflineReconnecting = "Connection lost. Reconnecting…";
    /// "The server is restarting. Retrying in {seconds} s.".
    OfflineRestart = "The server is restarting. Retrying in {seconds} s.";
    /// Offline banner after a failed try: no network on this computer.
    LostOffline = "This PC looks offline.";
    /// The same when nothing answers at the address. Argument: server.
    LostDown = "Can't reach {server}.";
    /// The same when the server took too long. Argument: server.
    LostSlow = "{server} does not answer.";
    /// The same when a filter answers instead of the server. Argument: server.
    LostFiltered = "The security filter of {server} is blocking the app.";
    /// Behind each of these. Argument: seconds.
    TryAgainIn = "Trying again in {seconds} s.";
    /// Behind each of these while it is tried.
    TryingAgain = "Trying again…";
    /// Offline banner, before an announced restart. Argument: seconds.
    RestartIn = "Server restarting in {seconds} s…";
    /// Offline banner, at the end of the restart countdown.
    RestartNow = "Server restarting…";
    /// "The server is busy. Reconnecting soon.".
    OfflineBusy = "The server is busy. Reconnecting soon.";
    /// "This version of OwnCord cannot read ... Trying again in {seconds} s".
    OfflineUnreadable =
        "This version of OwnCord cannot read what the server sent. Trying again in {seconds} s.";
    /// "Retry now".
    OfflineRetryNow = "Retry now";
    /// The narrow layout's menu button for the channel list (UI-10).
    ChannelsMenu = "Open navigation";
    /// "Member list".
    MemberListToggle = "Member List";
    /// "Connected".
    Connected = "Connected";
    /// "Connecting…".
    Connecting = "Connecting…";
    /// "Reconnecting…".
    Reconnecting = "Reconnecting…";
    /// "Offline".
    Offline = "Offline";
    /// "Online".
    Online = "Online";
    /// A count past 99: "99+".
    CountOver99 = "99+";
    /// "Idle" (UI-14 status menu).
    StatusIdle = "Idle";
    /// "Do Not Disturb".
    StatusDnd = "Do Not Disturb";
    /// "Invisible".
    StatusInvisible = "Invisible";
    /// Settings > Account: heading of the status section.
    StatusHeading = "Status";
    /// Row: the status others see.
    StatusShowMeAs = "Show me as";
    /// Note under it.
    StatusShowMeAsNote =
        "The same on every server. Do not disturb also silences desktop notifications.";
    /// A server did not take the status the user chose.
    StatusRefused = "Couldn't change your status on {server}. Try again.";
    /// The note under Do Not Disturb.
    StatusDndNote = "You will not receive desktop notifications";
    /// The note under Invisible.
    StatusInvisibleNote = "You will appear offline";
    /// The custom status field's placeholder.
    StatusCustomPlaceholder = "Set a custom status";
    /// Clears the custom status.
    StatusClearCustom = "Clear custom status";
    /// The emoji button of the custom status field.
    StatusEmoji = "Add an emoji to your custom status";
    /// A custom status past the limit: `{max}`.
    StatusTooLong = "At most {max} characters";
    /// A custom status past the limit, under its field: `{max}`.
    StatusCustomTooLong = "Custom status must be at most {max} characters.";
    /// The server did not take the custom status.
    CustomStatusRefused = "Couldn't set your custom status. Try again.";
    /// The same, during a moderator's timeout.
    CustomStatusTimedOut = "You can't set a custom status while you are timed out.";
    /// The same, during the server's wait for new members.
    CustomStatusNewMember =
        "New members wait a few minutes before they can set a custom status.";
    /// When the custom status goes away by itself.
    StatusClearAfter = "Clear after";
    /// "Today": at midnight.
    StatusClearToday = "Today";
    /// "4 hours".
    StatusClear4h = "4 hours";
    /// "1 hour".
    StatusClear1h = "1 hour";
    /// "30 minutes".
    StatusClear30m = "30 minutes";
    /// The custom status stays.
    StatusClearNever = "Don't clear";
    /// The end the custom status has already: `{when}`.
    StatusClearKeep = "As set (until {when})";
    /// The custom status goes later today: `{time}`.
    StatusClearsAt = "Clears at {time}";
    /// It goes on another day: `{date}`, `{time}`.
    StatusClearsOn = "Clears {date} at {time}";
    /// It goes at midnight.
    StatusClearsToday = "Clears today";
    /// The times a status can hold.
    StatusFor15m = "For 15 minutes";
    /// "For 1 hour".
    StatusFor1h = "For 1 hour";
    /// "For 8 hours".
    StatusFor8h = "For 8 hours";
    /// "For 24 hours".
    StatusFor24h = "For 24 hours";
    /// "For 3 days".
    StatusFor3d = "For 3 days";
    /// The status stays.
    StatusForever = "Forever";
    /// Folds the times of a status open or shut.
    StatusTimes = "Choose how long";
    /// Opens the status menu (the user bar's tooltip).
    StatusChange = "Change status";
    /// "Copy User ID".
    CopyUserId = "Copy User ID";
    /// "Close".
    Close = "Close";
    /// "Dismiss notification" (a toast's close button).
    ToastDismiss = "Dismiss notification";
    /// "Copied" (a message's text).
    ToastCopied = "Copied";
    /// "Link copied" (a web link's address).
    ToastLinkCopied = "Link copied";
    /// "Show / hide" (tray menu).
    TrayShowHide = "Show / hide";
    /// "Status" (tray menu).
    TrayStatus = "Status";
    /// "Mute / unmute" (tray menu).
    TrayMute = "Mute / unmute";
    /// "Deafen / undeafen" (tray menu).
    TrayDeafen = "Deafen / undeafen";
    /// "Open log folder" (tray menu).
    TrayOpenLogs = "Open log folder";
    /// What the first close to the tray says.
    TrayStillRunning = "OwnCord is still running in the tray";
    /// "Quit" (tray menu).
    TrayQuit = "Quit";
    /// "OwnCord" (tray tooltip).
    TrayTooltip = "OwnCord";
    /// "OwnCord — 1 unread mention".
    TrayTooltipUnreadOne = "OwnCord \u{2014} 1 unread mention";
    /// "OwnCord — {count} unread mentions".
    TrayTooltipUnread = "OwnCord \u{2014} {count} unread mentions";
    /// "{author} in {place}" (notification title).
    NoticeInPlace = "{author} in {place}";
    /// "{author} mentioned you in {place}" (notification title).
    NoticeMentioned = "{author} mentioned you in {place}";
    /// "New message in {place}" (notification title without an author).
    NoticeNewIn = "New message in {place}";
    /// "You were mentioned in {place}" (notification title without an author).
    NoticeMentionedIn = "You were mentioned in {place}";
    /// "{channel} › {thread}" (a followed thread's place).
    NoticeInThread = "{channel} \u{203a} {thread}";
    /// "Channel {id}": the name of a channel the client does not know.
    NoticeChannelFallback = "Channel {id}";
    /// "Spoiler": what a hidden spoiler shows in a notification
    /// body and in a search result.
    NoticeSpoiler = "Spoiler";
    /// "(spoiler)": what a hidden spoiler shows in a list's one-line
    /// preview.
    SpoilerHidden = "(spoiler)";
    /// "sent an attachment" (notification body).
    NoticeAttachmentOne = "sent an attachment";
    /// "sent {count} attachments" (notification body).
    NoticeAttachmentOther = "sent {count} attachments";
    /// "OwnCord" (notification title in streamer mode).
    NoticeStreamerTitle = "OwnCord";
    /// "New message" (notification body in streamer mode).
    NoticeStreamerBody = "New message";
    /// "Incoming call" (the notification of a call in streamer mode).
    NoticeStreamerCall = "Incoming call";
    /// "Missed call" (the notification of a missed call in streamer mode).
    NoticeStreamerMissedCall = "Missed call";
    /// "{name} (BOT)": a webhook's byline in a notification title.
    NoticeWebhookTagged = "{name} (BOT)";
    /// "Webhook": the byline of a webhook whose name is empty.
    NoticeWebhookUnknown = "Webhook";
    /// "{name} is calling you": the notification of a call that rings.
    NoticeCalling = "{name} is calling you";
    /// "Missed call from {name}": a notification, and a toast.
    NoticeMissedCall = "Missed call from {name}";
    /// "Open" (the click action of a notification).
    NoticeOpen = "Open";
}
