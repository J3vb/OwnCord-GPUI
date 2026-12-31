//! The channel list and its menu, pins and threads.

keys! {
    /// "Voice" (voice channels without a category).
    VoiceCategory = "Voice";
    /// On the lock of a channel that not everyone sees (UI-174).
    ChannelPrivate = "Private channel";
    /// The top bar's pin button (UI-29).
    PinsToggle = "Pins";
    /// The pins panel's title.
    PinsTitle = "Pinned Messages";
    /// The pins panel's close button.
    PinsClose = "Close pinned messages";
    /// The top bar's Threads button and its pop-out's title (UI-80).
    ThreadsTitle = "Threads";
    /// The pop-out's close button.
    ThreadsClose = "Close threads";
    /// The heading over the open threads.
    ThreadsActive = "Active threads";
    /// The heading over the archived ones.
    ThreadsArchived = "Archived threads";
    /// A channel without threads.
    ThreadsEmpty = "No threads yet";
    /// A page is on its way.
    ThreadsLoading = "Loading…";
    /// A page did not come.
    ThreadsFailed = "Couldn't load threads";
    /// Asks for that page again.
    ThreadsRetry = "Retry";
    /// The next page of the same group.
    ThreadsMore = "Load more";
    /// The first page of the archived threads.
    ThreadsShowArchived = "Show archived threads";
    /// The top bar's Media button (UI-98).
    MediaLabel = "Media and files";
    /// The window's title.
    MediaTitle = "Media";
    /// The window's close button.
    MediaClose = "Close media";
    /// Pictures and videos.
    MediaTabMedia = "Media";
    /// The other files.
    MediaTabFiles = "Files";
    /// The search field.
    MediaSearch = "Search file names";
    /// Over the choice of who posted them.
    MediaPostedBy = "Posted by";
    /// Over the choice of the order.
    MediaSort = "Sort";
    /// Over the months.
    MediaMonth = "Jump to a month";
    /// Files from everyone.
    MediaAnyone = "Anyone";
    /// The search over the people who may have posted them.
    MediaFindPerson = "Find a person";
    /// The order.
    MediaNewest = "Newest first";
    /// The order, the other way.
    MediaOldest = "Oldest first";
    /// The first page is on its way.
    MediaLoading = "Loading…";
    /// A page did not come.
    MediaFailed = "Couldn't load media.";
    /// A channel without pictures and videos.
    MediaEmpty = "No photos or videos in this channel yet.";
    /// A channel without other files.
    MediaEmptyFiles = "No files in this channel yet.";
    /// The filters leave nothing.
    MediaNoMatch = "Nothing matches your search.";
    /// What the viewer's own files take.
    MediaUsed = "You've used {used} of {quota}";
    /// The same, on a server without a limit.
    MediaUsedNoLimit = "{used} used";
    /// Opens Settings > My uploads.
    MediaManage = "Manage my uploads";
    /// The thread header's menu button.
    ThreadMore = "Thread actions";
    /// "in #general", under a thread's name.
    ThreadIn = "in #{channel}";
    /// A thread's state words.
    ThreadArchived = "Archived";
    /// Locked by a moderator.
    ThreadLocked = "Locked";
    /// The thread menu's entries.
    ThreadRename = "Rename thread";
    /// The thread menu's entry that opens the hide times.
    ThreadHideAfter = "Hide after inactivity";
    /// A hide time: an hour.
    ThreadHideHour = "1 hour";
    /// A hide time: a day.
    ThreadHideDay = "24 hours";
    /// A hide time: three days.
    ThreadHideDays = "3 days";
    /// A hide time: a week.
    ThreadHideWeek = "1 week";
    /// The thread menu's Unfollow in the sidebar.
    ThreadUnfollow = "Unfollow Thread";
    /// The rest of a channel's followed threads: `{n}` more.
    ThreadMoreFollowed = "{n} more";
    /// Folds that rest again.
    ThreadFewerFollowed = "Show fewer";
    /// A thread's pin button.
    ThreadPins = "Pinned messages";
    /// Archive.
    ThreadArchive = "Archive thread";
    /// Unarchive.
    ThreadUnarchive = "Unarchive thread";
    /// Lock.
    ThreadLock = "Lock thread";
    /// Unlock.
    ThreadUnlock = "Unlock thread";
    /// Delete.
    ThreadDelete = "Delete thread";
    /// The delete dialog.
    ThreadDeleteTitle = "Delete thread?";
    /// Its text.
    ThreadDeleteBody =
        "\u{201c}{name}\u{201d} and all of its messages will be deleted. This can't be undone.";
    /// Its button.
    ThreadDeleteConfirm = "Delete Thread";
    /// In place of the composer of a locked thread.
    ThreadComposerLocked = "Thread locked";
    /// Above the composer of an archived thread.
    ThreadComposerArchived = "Archived. Sending reopens it.";
    /// In place of a deleted starter message.
    ThreadStarterDeleted = "The original message was deleted";
    /// "The original message isn't available".
    ThreadStarterUnavailable = "The original message isn't available";
    /// "Resize thread panel" (the handle on its left edge).
    ThreadResize = "Resize thread panel";
    /// Why a thread change did not go through.
    ThreadEditForbidden = "You can't change this thread's settings";
    /// The thread is gone.
    ThreadEditGone = "This thread no longer exists";
    /// Anything else.
    ThreadEditFailed = "Couldn't save the thread settings";
    /// The thread is locked.
    ThreadEditLocked = "This thread is locked, so its settings can't be changed";
    /// A change of tags the server does not take.
    ThreadEditBadTags = "Check the tags, then try again";
    /// A pin card's Unpin.
    PinsUnpin = "Unpin message";
    /// A pinned message's Jump button.
    PinsJump = "Jump to message";
    /// The thread panel's Follow button (UI-31).
    ThreadFollow = "Follow";
    /// On the button of a thread the user does not follow.
    ThreadFollowHint = "Follow this thread to see it in the sidebar";
    /// On the button of a thread the user follows.
    ThreadUnfollowHint = "Unfollow this thread";
    /// The same button while the viewer follows the thread.
    ThreadFollowing = "Following";
    /// The thread panel's close button.
    ThreadClose = "Close thread";
    /// A thread with one reply.
    ThreadReplyOne = "1 reply";
    /// A thread's reply count: "{n} replies".
    ThreadReplies = "{n} replies";
    /// A thread without messages.
    ThreadNoMessages = "No messages yet";
    /// A thread with one message.
    ThreadMessageOne = "1 message";
    /// A thread's message count: "{n} messages".
    ThreadMessages = "{n} messages";
    /// Past the count a thread is told exactly: "{n}+ messages".
    ThreadMessagesCapped = "{n}+ messages";
    /// A thread's last message, under a minute ago.
    ThreadAgoNow = "just now";
    /// A thread's last message: "{n} min ago".
    ThreadAgoMinutes = "{n} min ago";
    /// A thread's last message: "{n} h ago".
    ThreadAgoHours = "{n} h ago";
    /// A thread's last message: "{n} d ago".
    ThreadAgoDays = "{n} d ago";
    /// The thread composer's placeholder.
    ThreadPlaceholder = "Reply in thread";
    /// The message menu's Create thread (UI-31).
    MenuCreateThread = "Create Thread";
    /// The Create Thread dialog's title.
    ThreadCreateTitle = "Create Thread";
    /// The dialog's name field label.
    ThreadNameLabel = "Thread name";
    /// The dialog's help line: whose message the thread starts from.
    ThreadCreateHint = "Starts from {name}'s message. {max} characters max.";
    /// The dialog's main button.
    ThreadCreateSubmit = "Create Thread";
    /// The dialog with no usable name.
    ThreadNameRequired = "Give the thread a name (up to {max} characters)";
    /// Create refused: no right to start one here.
    ThreadCreateForbidden = "You can't start a thread here";
    /// Create refused: the message is gone.
    ThreadCreateGone = "That message is no longer available";
    /// Create refused: too many.
    ThreadCreateRateLimited = "You're creating threads too fast. Try again in a few minutes";
    /// Create refused: the name.
    ThreadCreateBadRequest = "Check the thread name, then try again";
    /// Create refused: the viewer is timed out.
    ThreadCreateTimedOut = "You're timed out";
    /// No answer came.
    ThreadCreateUnconfirmed = "No answer from the server. Check your connection and try again";
    /// Any other refusal.
    ThreadCreateFailed = "Couldn't create the thread";
    /// The pins panel with no pins.
    PinsEmpty = "This channel doesn't have any pinned messages… yet!";
    /// The pins panel when the read failed.
    PinsLoadFailed = "Failed to load pinned messages";
    /// A channel row's type: "Text".
    KindText = "Text";
    /// A channel row's type: "Voice".
    KindVoice = "Voice";
    /// A channel row's type: "Announcement".
    KindAnnouncement = "Announcement";
    /// A channel row's type: "Forum".
    KindForum = "Forum";
    /// The channel menu's heading, before the channel's name.
    MenuChannel = "Channel";
    /// The entry of a voice channel's menu that shows its chat without
    /// joining the call.
    MenuOpenChat = "Open chat";
    /// The channel menu's last entry in developer mode.
    MenuCopyChannelId = "Copy Channel ID";
    /// The channel menu's entry that reads the channel.
    MenuMarkRead = "Mark as Read";
    /// The channel menu's entry that pins the channel in the sidebar.
    MenuPinToTop = "Pin to Top";
    /// The channel menu's entry that takes it out of the pinned group.
    MenuUnpinFromTop = "Unpin";
    /// A channel pin the server did not take.
    ChannelPinFailed = "Couldn't pin the channel. Try again.";
    /// A channel unpin the server did not take.
    ChannelUnpinFailed = "Couldn't unpin the channel. It is still pinned. Try again.";
    /// The pin list is full, for a channel.
    ChannelPinFull = "You can't pin more channels. Unpin one first.";
    /// The sidebar's heading over the pinned channels.
    PinnedGroup = "Pinned";
    /// The channel menu's entry that opens the mute lengths.
    MenuMute = "Mute Channel";
    /// The channel menu's entry that ends a mute.
    MenuUnmute = "Unmute Channel";
    /// Opens the window that deletes the channel's newest messages.
    MenuPurge = "Purge Messages…";
    /// A mute length: `{count}` minutes.
    MenuMuteMinutes = "For {count} Minutes";
    /// A mute length: one hour.
    MenuMuteHour = "For 1 Hour";
    /// A mute length: `{count}` hours.
    MenuMuteHours = "For {count} Hours";
    /// A mute without an end.
    MenuMuteForever = "Until I turn it back on";
    /// Beside Unmute, today.
    MenuMutedUntil = "Muted until {time}";
    /// Beside Unmute, another day.
    MenuMutedUntilDate = "Muted until {date}, {time}";
    /// The channel menu's entry that opens its notification levels.
    MenuNotifySettings = "Notification Settings";
    /// The channel follows the server; `{level}` is what that gives.
    MenuNotifyDefault = "Use Server Default ({level})";
    /// The category menu's entry that reads its channels.
    MenuMarkCategoryRead = "Mark Category as Read";
    /// The category menu's entry that unfolds it.
    MenuExpandCategory = "Expand Category";
    /// The category menu's entry that folds it.
    MenuCollapseCategory = "Collapse Category";
    /// The category menu's entry that folds every category.
    MenuCollapseAll = "Collapse All Categories";
    /// The category menu's entry that unfolds every category.
    MenuExpandAll = "Expand all categories";
    /// The message menu's Pin message.
    MenuPin = "Pin Message";
    /// The message menu's Unpin message.
    MenuUnpin = "Unpin Message";
    /// The message menu's Delete message.
    MenuDelete = "Delete Message";
    /// The message menu's Report, to the server's moderators.
    MenuReport = "Report";
}
