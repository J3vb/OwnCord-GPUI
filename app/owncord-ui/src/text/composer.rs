//! The message box: sending, replies, suggestions, emoji and uploads.

keys! {
    /// "Message waits until you are back online" (the composer offline).
    ComposerOffline = "Message waits until you are back online";
    /// "You can't send messages until {time}." (a timeout; the composer).
    PostTimedOut = "You can't send messages until {time}";
    /// "New members can post in {time}." (a countdown; the composer).
    PostNewMember = "New members can post in {time}";
    /// "Text chat is turned off in this voice channel.".
    PostVoiceChatOff = "Text chat is turned off in this voice channel";
    /// "Only moderators can post in announcement channels.".
    PostAnnouncementOnly = "Only moderators can post in announcement channels";
    /// "You don't have permission to send messages here.".
    PostNotAllowed = "You don't have permission to send messages here";
    /// A 1:1 DM with someone the viewer blocked.
    PostBlockedByMe = "You've blocked this user. Unblock to send messages.";
    /// A 1:1 DM the server refuses, without saying why.
    PostDmRefused = "You can't message this user right now.";
    /// Not sent: slow mode.
    SendFailSlowMode = "Slow mode — wait before sending again";
    /// Not sent: too many at once.
    SendFailRateLimited = "You're sending too fast — try again in a moment";
    /// The server did not get to it in time.
    SendFailServerBusy = "The server is busy — retry in a moment";
    /// Not sent: no right to post here.
    SendFailForbidden = "You don't have permission to post here";
    /// Refused, and the message has files: the same text would have gone out without them.
    SendFailFilesForbidden = "You don't have permission to attach files here";
    /// Not sent: a moderator's timeout runs.
    SendFailTimedOut = "You're timed out";
    /// Not sent: the server's wait for new members runs.
    SendFailNewMember = "New members wait a few minutes before they can do this.";
    /// Not sent: too many mentions.
    SendFailMentions = "Too many mentions, wait a moment.";
    /// Not sent: the sticker was removed from the server.
    SendFailSticker = "That sticker no longer exists";
    /// Not sent: refused for another reason.
    SendFailRejected = "Message rejected";
    /// Not sent, as far as known: the server never answered.
    SendFailUnconfirmed = "Delivery not confirmed — check the conversation before retrying";
    /// Not sent before the app closed.
    SendFailRecovered = "Recovered pending message — retry when you're ready";
    /// Not sent, and too old to send again.
    SendFailExpired = "This message's retry window expired. Copy the text to send a new message.";
    /// "Couldn't upload the file. Try again.".
    UploadFailed = "Upload failed";
    /// "Upload cancelled".
    UploadCancelled = "Upload cancelled";
    /// Sends the message again.
    SendRetry = "Retry";
    /// The line over a message box whose text is too long.
    ComposerTooLong = "{count} characters over the limit";
    /// The same, by one character.
    ComposerTooLongOne = "1 character over the limit";
    /// Beside it: moves the text into a file called {name}.
    ComposerTooLongAsFile = "Send as {name}";
    /// The message box ring's tooltip near the length limit.
    ComposerRoom = "{count} characters left";
    /// The same for one.
    ComposerRoomOne = "1 character left";
    /// The message box ring's tooltip while slow mode counts down.
    ComposerSlowMode = "Slow mode is on: one message every {seconds}s";
    /// The Send button.
    ComposerSend = "Send message";
    /// Under the message box, after the Enter key.
    ComposerKeysSend = "send";
    /// Under the message box, after the Shift+Enter keys.
    ComposerKeysNewLine = "new line";
    /// The key that sends.
    ComposerKeyEnter = "Enter";
    /// The keys that start a new line.
    ComposerKeyShiftEnter = "Shift+Enter";
    /// The GIF button, and the tag on a GIF.
    ComposerGif = "GIF";
    /// The sticker button.
    ComposerStickers = "Stickers";
    /// Clicking the GIF that waits in the message box.
    ComposerGifChange = "Change GIF";
    /// Takes the GIF out of the message box.
    ComposerGifRemove = "Remove GIF";
    /// The popup's tab with GIFs.
    PickerGifs = "GIFs";
    /// The popup's tab with stickers.
    PickerStickers = "Stickers";
    /// The popup's tab with emoji.
    PickerEmoji = "Emoji";
    /// The sticker search's placeholder.
    StickerSearch = "Search stickers";
    /// The stickers sent last.
    StickerRecent = "Recent";
    /// Every sticker of the server.
    StickerAll = "All stickers";
    /// A sticker search without a result.
    StickerNoMatch = "No stickers match your search";
    /// The server has no stickers.
    StickerNone = "This server has no stickers yet";
    /// Where to add stickers, for who can.
    StickerNoneHint = "Add some in the server admin panel under Stickers (you have the Manage Server permission).";
    /// The reaction picker's search placeholder.
    EmojiSearch = "Search emoji...";
    /// Under the emoji grid.
    EmojiAddSeveral = "Shift+click to add several";
    /// The reaction picker when nothing matches.
    EmojiEmpty = "No emoji found";
    /// Picker category "Recent".
    EmojiRecent = "Recent";
    /// Picker category "Smileys".
    EmojiSmileys = "Smileys";
    /// Picker category "People".
    EmojiPeople = "People";
    /// Picker category "Nature".
    EmojiNature = "Nature";
    /// Picker category "Food".
    EmojiFood = "Food";
    /// Picker category "Travel".
    EmojiTravel = "Travel";
    /// Picker category "Activities".
    EmojiActivities = "Activities";
    /// Picker category "Objects".
    EmojiObjects = "Objects";
    /// Picker category "Symbols".
    EmojiSymbols = "Symbols";
    /// Picker category "Flags".
    EmojiFlags = "Flags";
    /// "Server": the heading of the server's own emoji.
    EmojiServer = "Server";
    /// Who reacted: "{names} reacted with {emoji}".
    Reacted = "{names} reacted with {emoji}";
    /// Who reacted, past the names shown: "{names} and 1 other reacted with {emoji}".
    ReactedOthersOne = "{names} and 1 other reacted with {emoji}";
    /// Who reacted, past the names shown: "{names} and {n} others reacted with {emoji}".
    ReactedOthers = "{names} and {n} others reacted with {emoji}";
    /// The last two names of a list: "{rest} and {last}".
    ListAnd = "{rest} and {last}";
    /// The viewer among the names: "{name} (you)".
    ReactedYou = "{name} (you)";
    /// The who-reacted tooltip while the names load.
    ReactedLoading = "Loading…";
    /// Autocomplete heading: "Members matching @{query}".
    AcMembersMatching = "Members matching @{query}";
    /// Autocomplete heading for a bare `@`: "Members".
    AcMembers = "Members";
    /// Autocomplete heading: "Roles".
    AcRoles = "Roles";
    /// Autocomplete heading: "Channels matching #{query}".
    AcChannelsMatching = "Channels matching #{query}";
    /// Autocomplete heading for a bare `#`: "Channels".
    AcChannels = "Channels";
    /// Autocomplete heading: "Emoji matching :{query}".
    AcEmojiMatching = "Emoji matching :{query}";
    /// The `@everyone` row's note.
    AcEveryone = "Notify everyone in this channel";
    /// The `@here` row's note.
    AcHere = "Notify everyone who is online";
    /// A role row's note: "1 member".
    AcRoleMembersOne = "1 member";
    /// A role row's note: "{n} members".
    AcRoleMembers = "{n} members";
    /// The autocomplete footer.
    AcHint = "Tab or Enter to pick \u{b7} Up / Down to move \u{b7} Esc to close";
    /// Autocomplete heading over the built-in commands.
    AcCommands = "Commands";
    /// The grey words beside a server emoji.
    AcServerEmoji = "Server emoji";
    /// The grey words beside a person with a display name.
    AcUserDetail = "@{username} \u{b7} {role}";
    /// What /shrug does.
    SlashShrug = "Appends \u{af}\\_(\u{30c4})_/\u{af} to your message";
    /// What /tableflip does.
    SlashTableflip = "Appends (╯°□°)╯︵ ┻━┻ to your message";
    /// What /unflip does.
    SlashUnflip = "Appends ┬─┬ノ( º _ ºノ) to your message";
    /// What /spoiler does.
    SlashSpoiler = "Marks your message as a spoiler";
    /// What /me does.
    SlashMe = "Shows your message in italics";
    /// A command that needs text was sent without any.
    SlashNeedsText = "/{name} needs some text";
    /// The edit hint: "enter to" before the save link.
    EditEnterTo = "enter to";
    /// The emoji picker's skin tone button.
    EmojiSkinTone = "Skin tone";
    /// A message box's emoji button.
    ComposerEmoji = "Emoji";
    /// The reply bar above the composer (UI-26).
    ReplyingTo = "Replying to {username}";
    /// The reply bar's ping toggle, on.
    ReplyPingOn = "@ ON";
    /// The reply bar's ping toggle, off.
    ReplyPingOff = "@ OFF";
    /// The ping toggle's tooltip.
    ReplyPingLabel = "Mention the author of the message you reply to";
    /// The reply bar's close button.
    ReplyCancel = "Cancel reply";
    /// The composer's placeholder in a DM, "Message @{name}" (UI-12).
    ComposerPlaceholderDm = "Message @{name}";
    /// The composer's placeholder in a group, "Message {name}".
    ComposerPlaceholderGroup = "Message {name}";
    /// Over the message box: the client has too much waiting to take more.
    ComposerBusy = "You're sending too fast — try again in a moment";
    /// Over the message box: its server is signed out.
    ComposerNoSession = "Not sent: you are not signed in to this server.";
    /// Over the message box: the outbox is full.
    ComposerOutboxFull = "Too many unsent messages. Retry or delete the failed ones first.";
    /// Under the message box: the message was refused.
    ComposerNotSent = "Failed to send";
    /// Over the message box: a sticker, a GIF or files without text were refused.
    ComposerNotSentNoText = "Failed to send";
    /// Over the message box: slow mode held back a sticker or a GIF.
    ComposerSlowModeWait = "Slow mode — wait before sending again";
    /// "Message {channel}": a voice channel's chat.
    ComposerPlaceholderVoice = "Message {channel}";
    /// The "+" of a message box.
    PlusLabel = "Attach";
    /// The "+" menu: files.
    PlusUpload = "Upload";
    /// The "+" menu: the stickers.
    PlusSticker = "Sticker";
    /// The "+" menu: a new poll.
    PlusPoll = "Poll";
    /// "File uploads are not available.".
    AttachUnavailable = "File uploads not available";
    /// "Uploads are turned off on this server.".
    AttachServerDisabled = "Uploads are disabled on this server";
    /// "You can't attach files in this channel.".
    AttachNotAllowed = "You can't attach files in this channel";
    /// While the server's wait for new members runs.
    AttachNewMember = "New members wait a few minutes before they can do this.";
    /// "Remove attachment {filename}".
    AttachRemove = "Remove attachment {filename}";
    /// "Mark as spoiler".
    AttachMarkSpoiler = "Mark as spoiler";
    /// "Dismiss".
    AttachDismiss = "Dismiss";
    /// "Remove".
    AttachRemoveFile = "Remove";
    /// "Add a message (Enter sends when uploads finish)".
    ComposerWithFiles = "Add a message (Enter sends when uploads finish)";
    /// "Drop to upload to {target}".
    DropToUpload = "Upload to {target}";
    /// "Up to {max} files, {limit} MB each on this server".
    DropHint = "You can add a message before you send it";
    /// "{filename} is too large. The limit on this server is {limit} MB.".
    UploadTooLarge = "File too large: {filename} exceeds {limit} MB limit";
    /// "{filename} can't be uploaded: this server doesn't allow .{ext} files.".
    UploadTypeBlocked = "{filename} can't be uploaded: this server doesn't allow .{ext} files";
    /// "{filename} can't be uploaded: this server only accepts certain file types.".
    UploadTypeNotAccepted = "{filename} can't be uploaded: this server only accepts certain file types";
    /// "You can attach at most {max} files to a message.".
    UploadTooMany = "You can attach at most {max} files to a message";
    /// "Couldn't upload the file. {detail}".
    UploadFailedDetail = "Upload failed: {detail}";
    /// "Some files weren't sent. Send again to attach them, or remove them.".
    UploadNotAttached = "Some files weren't sent — send again to attach them, or remove them";
    /// "Your storage is full. Delete files or ask a server admin.".
    UploadQuotaFull = "Your storage is full — delete files or ask a server admin.";
    /// "The server is low on disk space. Try again later.".
    UploadLowDisk = "The server is low on disk space — try again later.";
    /// "The server couldn't store it. Try again.".
    UploadNotStored = "The server could not store that. Try again.";
    /// "The upload took too long for this connection. Try a smaller file or a faster network.".
    UploadTimedOut =
        "The upload took too long for this connection. Try a smaller file or a faster network.";
    /// "The server is temporarily unavailable. Try again.".
    UploadServerUnavailable = "The server is temporarily unavailable. Try again.";
    /// "Your session has expired. Sign in again.".
    UploadSessionExpired = "Your session has expired — sign in again.";
    /// "No connection to the server. Try again.".
    UploadNoConnection = "No connection to the server. Try again.";
    /// "The file can't be read. Pick another one.".
    UploadUnreadable = "The file can't be read. Pick another one.";
    /// "Cancel upload".
    UploadCancel = "Cancel upload";
    /// "Retry".
    UploadRetry = "Retry";
    /// "Uploading 1 file".
    UploadingOne = "Uploading 1 file";
    /// "Uploading {count} files".
    UploadingMany = "Uploading {count} files";
}
