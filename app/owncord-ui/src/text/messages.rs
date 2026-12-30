//! The message list and what acts on a message.

keys! {
    /// "Message #{channel}".
    ComposerPlaceholder = "Message #{channel}";
    /// "Today at {time}".
    DateToday = "Today at {time}";
    /// "Yesterday at {time}".
    DateYesterday = "Yesterday at {time}";
    /// "Welcome to #{channel}" (an empty channel).
    ChannelWelcome = "Welcome to #{channel}";
    /// "This is the start of the channel. Say hi!".
    ChannelWelcomeHint = "This is the start of the channel. Say hi!";
    /// "Today" (a day divider).
    DayToday = "Today";
    /// "Yesterday" (a day divider).
    DayYesterday = "Yesterday";
    /// "Message pinned".
    ToastPinned = "Message pinned";
    /// "Message unpinned".
    ToastUnpinned = "Message unpinned";
    /// "Couldn't pin the message. Try again.".
    ToastPinFailed = "Couldn't pin the message. Try again.";
    /// "Couldn't unpin the message. It is still pinned. Try again.".
    ToastUnpinFailed = "Couldn't unpin the message. It is still pinned. Try again.";
    /// "Couldn't delete the message. It is still there. Try again.".
    ToastDeleteFailed = "Couldn't delete the message. It is still there. Try again.";
    /// Deleting, pinning or unpinning got no answer: nobody knows if it happened.
    ToastActionUnconfirmed =
        "No answer from the server. Look at the message before you try again.";
    /// "Couldn't edit the message. It is as it was. Try again.".
    ToastEditFailed = "Couldn't edit the message. It is as it was. Try again.";
    /// No save dialog can be opened.
    SaveUnavailable = "This system has no save dialog, so the file was not saved.";
    /// An edit got no answer and the reader has moved on.
    ToastEditUnconfirmed = "Your edit was not confirmed. Edit the message again to check it.";
    /// The message being edited was deleted.
    ToastEditDeleted = "The message you were editing was deleted.";
    /// The row of the message being edited was let go.
    ToastEditRowGone = "The message you were editing is no longer shown. Your text is kept.";
    /// "This message has reached the reaction limit (20).".
    ReactionLimit = "This message has reached the reaction limit (20).";
    /// "Slow down! Please wait before reacting again."
    ReactionSlowDown = "Slow down! Please wait before reacting again.";
    /// "Couldn't change your reaction. Try again.".
    ReactionFailed = "Couldn't change your reaction. Try again.";
    /// "You can't add reactions in this channel.".
    ReactionChannelLocked = "You can't add reactions in this channel.";
    /// "You can't add reactions until {time}.".
    ReactionTimedOut = "You can't add reactions until {time}.";
    /// While the server's wait for new members runs.
    ReactionNewMember = "New members can add reactions at {time}.";
    /// "You're marking messages too fast. Try again in a moment."
    MarkUnreadSlowDown = "You're marking messages too fast. Try again in a moment.";
    /// "Couldn't mark it as unread. Try again."
    MarkUnreadFailed = "Couldn't mark it as unread. Try again.";
    /// "Couldn't mark it as unread. Check your connection and try again."
    MarkUnreadNotSent = "Couldn't mark it as unread. Check your connection and try again.";
    /// A jump to a channel that is gone or hidden.
    JumpChannelGone = "That channel isn't available.";
    /// A jump to a message that was deleted.
    JumpGone = "That message no longer exists.";
    /// A jump whose history could not be read.
    JumpFailed = "Couldn't jump to that message. Try again.";
    /// "User ID copied".
    ToastUserIdCopied = "User ID copied";
    /// "Channel ID copied".
    ToastChannelIdCopied = "Channel ID copied";
    /// "Message ID copied".
    ToastMessageIdCopied = "Message ID copied";
    /// "@unknown-user": a user mention that resolves to no member.
    MentionUnknownUser = "@unknown-user";
    /// "@deleted-role": a role mention that resolves to no role.
    MentionDeletedRole = "@deleted-role";
    /// "Copy" on a code block.
    CodeCopy = "Copy";
    /// "Copied!" on a code block, just after the click.
    CodeCopied = "Copied!";
    /// "Go to {channel}": the tooltip of a channel mention.
    ChannelGoTo = "Go to {channel}";
    /// "Jump to message in {channel}": the tooltip of a pasted message link.
    MessageJumpIn = "Jump to message in {channel}";
    /// "{channel} › Jump": a pasted message link.
    MessageLinkJump = "{channel} › Jump";
    /// "now" (`<t:..:R>`).
    RelNow = "now";
    /// "in {amount}" (`<t:..:R>`).
    RelIn = "in {amount}";
    /// "{amount} ago" (`<t:..:R>`).
    RelAgo = "{amount} ago";
    /// "1 second" (`<t:..:R>`).
    RelSecond = "1 second";
    /// "{n} seconds" (`<t:..:R>`).
    RelSeconds = "{n} seconds";
    /// "1 minute" (`<t:..:R>`).
    RelMinute = "1 minute";
    /// "{n} minutes" (`<t:..:R>`).
    RelMinutes = "{n} minutes";
    /// "1 hour" (`<t:..:R>`).
    RelHour = "1 hour";
    /// "{n} hours" (`<t:..:R>`).
    RelHours = "{n} hours";
    /// "1 day" (`<t:..:R>`).
    RelDay = "1 day";
    /// "{n} days" (`<t:..:R>`).
    RelDays = "{n} days";
    /// "1 month" (`<t:..:R>`).
    RelMonth = "1 month";
    /// "{n} months" (`<t:..:R>`).
    RelMonths = "{n} months";
    /// "1 year" (`<t:..:R>`).
    RelYear = "1 year";
    /// "{n} years" (`<t:..:R>`).
    RelYears = "{n} years";
    /// A reply whose original is gone (UI-26).
    ReplyDeleted = "Original message was deleted";
    /// A reply whose original is not loaded; a click goes to it.
    ReplyUnloaded = "Go to the original message";
    /// The line of one blocked person's message (UI-85).
    BlockedRunOne = "1 blocked message";
    /// The line of several in a row: "{count} blocked messages".
    BlockedRunMany = "{count} blocked messages";
    /// Shows the messages under the line.
    BlockedRunShow = "Show";
    /// Folds them again.
    BlockedRunHide = "Hide";
    /// Under a list that leaves out one blocked person's message (UI-190).
    LeftOutMessage = "1 blocked message left out";
    /// Several of them.
    LeftOutMessages = "{count} blocked messages left out";
    /// Under a forum's list, for one post.
    LeftOutPost = "1 blocked post left out";
    /// Several of them.
    LeftOutPosts = "{count} blocked posts left out";
    /// In the media window's header: files of blocked people, "2 blocked".
    LeftOutFiles = "{count} blocked";
    /// A reply to a message with attachments and no text, "Attachment" (UI-26).
    ReplyAttachment = "Attachment";
    /// The hover bar's Reply.
    ActionReply = "Reply";
    /// After an edited message's text.
    MessageEdited = "(edited)";
    /// The line under a message that was not sent: "Not sent. {why}".
    SendNotSent = "Not sent. {why}";
    /// The label beside a webhook's name.
    TagWebhook = "BOT";
    /// Its tooltip.
    TagWebhookTitle = "Posted by a webhook";
    /// The label beside the name of an imported message's author.
    TagImported = "IMPORTED";
    /// Its tooltip.
    TagImportedTitle = "Imported from Discord";
    /// Drops the message that was not sent.
    SendDelete = "Delete";
    /// The label on the line above the first unread message (UI-51).
    NewLine = "NEW";
    /// The key the NEW line names.
    NewLineKey = "Esc";
    /// What that key does.
    NewLineHint = "mark read";
    /// The unread bar: "{count} new messages since {time}".
    UnreadSince = "{count} new messages since {time}";
    /// The same, for one message: "1 new message since {time}".
    UnreadSinceOne = "{count} new message since {time}";
    /// The unread bar with more than the server counts.
    UnreadMany = "{count} new messages";
    /// The unread bar's button.
    UnreadMarkRead = "Mark as read";
    /// The round button back to the newest message.
    ToNewest = "Scroll to bottom";
    /// The pill over old history.
    JumpToPresent = "Jump to present";
    /// The hover bar's React button: "React".
    ActionReact = "React";
    /// The menu's "Add Reaction", also the + chip's name.
    MenuAddReaction = "Add Reaction";
    /// A pin row: "{author} pinned {message} to this channel. See all {pins}."
    PinRow = "{author} pinned {message} to this channel. See all {pins}.";
    /// A pin row's "a message".
    PinRowMessage = "a message";
    /// A pin row's "pinned messages", which opens the pins panel.
    PinRowPins = "pinned messages";
    /// The hover bar's Edit (own messages).
    ActionEdit = "Edit";
    /// The message menu's Edit Message.
    MenuEdit = "Edit Message";
    /// The edit field's label (UI-28).
    EditLabel = "Edit message";
    /// The edit hint: "escape to" before the cancel link.
    EditEscapeTo = "escape to";
    /// The edit hint's cancel link.
    EditCancel = "cancel";
    /// The edit hint's separator.
    EditSeparator = "\u{2022}";
    /// The edit hint's save link.
    EditSave = "save";
    /// An edit over the length limit: "{max}".
    EditTooLong = "A message can be at most {max} characters.";
    /// Under the edit field: the server did not take the edit.
    EditFailed = "Couldn't edit the message. Your text is still here. Try again.";
    /// Under the edit field: no answer to the edit came.
    EditUnconfirmed = "No answer from the server. Your text is still here. Try again.";
    /// The hover bar's Pin.
    ActionPin = "Pin";
    /// The hover bar's Unpin.
    ActionUnpin = "Unpin";
    /// The hover bar's Delete.
    ActionDelete = "Delete";
    /// The hover bar's More (opens the message menu).
    ActionMore = "More";
    /// A quick reaction's tooltip.
    ActionReactWith = "React with {name}";
    /// The message menu's Copy Message ID (developer mode).
    MenuCopyId = "Copy Message ID";
    /// The message menu's Copy Text.
    MenuCopyText = "Copy Text";
    /// Message menu: copies the selected part.
    MenuCopySelection = "Copy";
    /// Message menu: makes it and later messages unread again.
    MenuMarkUnread = "Mark Unread";
    /// Message menu: copies the message's link.
    MenuCopyMessageLink = "Copy Message Link";
    /// The message menu's bar: what it is for.
    MenuMessage = "Message";
    /// The heading over Delete and Report in the message menu.
    MenuModerate = "Moderate";
    /// The message menu's Report Message.
    MenuReportMessage = "Report Message";
    /// The menu entry that copies the link under the pointer.
    MenuCopyWebLink = "Copy link";
    /// The menu entry that opens the link under the pointer.
    MenuOpenLink = "Open link";
    /// The Delete key's name on a menu entry.
    MenuKeyDelete = "Del";
    /// The channel menu's entry that copies a link to it.
    MenuCopyLink = "Copy link";
    /// The delete dialog's title (UI-28).
    DeleteTitle = "Delete message?";
    /// The delete dialog's text.
    DeleteBody = "This message will be permanently deleted for everyone.";
    /// The delete dialog's tip.
    DeleteShiftTip = "Tip: hold Shift when you click Delete to skip this.";
    /// The message the delete dialog asks about: "{author}: {text}".
    DeletePreview = "{author}: {text}";
    /// A welcome row's greetings, one per row by its id.
    Welcome0 = "{name} just joined. Say hi!";
    /// The second greeting.
    Welcome1 = "Welcome, {name}. We hope you brought snacks.";
    /// The third greeting.
    Welcome2 = "{name} just showed up.";
    /// The fourth greeting.
    Welcome3 = "Everyone welcome {name}!";
    /// The fifth greeting.
    Welcome4 = "Glad you're here, {name}.";
    /// A welcome row's button.
    Wave = "👋 Wave to say hi!";
    /// The button once the viewer waved.
    Waved = "👋 Waved";
    /// Under the message box while a message is picked: what the arrows do.
    PickMove = "move";
    /// What Enter does with the picked message.
    PickMenu = "menu";
    /// What Enter does with the picked line of blocked messages.
    PickShow = "show";
    /// What R does with it.
    PickReply = "reply";
    /// What E does with it.
    PickEdit = "edit";
    /// What Escape does.
    PickBack = "back to typing";
    /// History that could not be read.
    MessagesLoadFailed = "Couldn't load messages.";
    /// Reads it again.
    MessagesRetry = "Retry";
}
