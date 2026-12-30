//! Changing the server's channels and categories. The texts are those of
//! J3vb/OwnCord (AGPL-3.0): `Client/src/i18n/shell.ts`.

keys! {
    /// The menu entry, the dialog's title and its button (UI-111).
    CategoryCreate = "Create category";
    /// The same for another name.
    CategoryRename = "Rename category";
    /// The same for removing one.
    CategoryDelete = "Delete category";
    /// The menu's order entries.
    CategoryMoveUp = "Move category up";
    /// Down.
    CategoryMoveDown = "Move category down";
    /// The field's label.
    CategoryName = "Category name";
    /// The empty field.
    CategoryNamePlaceholder = "New category";
    /// Nothing was typed.
    CategoryNameRequired = "Enter a category name.";
    /// More than `{max}` characters.
    CategoryNameTooLong = "Use at most {max} characters.";
    /// The server has one of that name.
    CategoryNameTaken = "A category with that name already exists.";
    /// The server did not make it.
    CategoryCreateFailed = "Couldn't create the category. Try again.";
    /// The server did not rename it.
    CategoryRenameFailed = "Couldn't rename the category. It keeps its old name. Try again.";
    /// The server did not remove it.
    CategoryDeleteFailed = "Couldn't delete the category. It is still there. Try again.";
    /// The server did not move it.
    CategoryOrderFailed = "Couldn't save the order of the categories. It is as it was. Try again.";
    /// Another manager was first.
    CategoryListChanged = "The category list changed. Showing the latest order.";
    /// What deleting `{category}` does.
    CategoryDeleteWarning =
        "Delete the category {category}? Its channels move to no category. No channels or messages are deleted.";
    /// A channel's menu: one place up in its group.
    ChannelMoveUp = "Move up";
    /// One place down.
    ChannelMoveDown = "Move down";
    /// The server did not take a channel's new place.
    ChannelMoveFailed = "Couldn't move the channel. It is where it was. Try again.";
    /// The menu entry and the "+" that open the dialog.
    ChannelCreateMenu = "Create channel";
    /// The dialog's title and its button (UI-109).
    ChannelCreate = "Create channel";
    /// Beside the title: `{group}`.
    ChannelCreateIn = "in {group}";
    /// A card, and what the type is for.
    ChannelTypeText = "Text";
    /// Text.
    ChannelTypeTextHint = "Chat, images and links";
    /// A card.
    ChannelTypeVoice = "Voice";
    /// Voice.
    ChannelTypeVoiceHint = "Talk, camera and screen share";
    /// A card.
    ChannelTypeAnnouncement = "Announcement";
    /// Announcement.
    ChannelTypeAnnouncementHint = "Only some roles can post";
    /// A card.
    ChannelTypeForum = "Forum";
    /// Forum.
    ChannelTypeForumHint = "Posts, each with its own replies";
    /// A field.
    ChannelName = "Name";
    /// The empty name of a text channel.
    ChannelNameText = "general";
    /// The empty name of a voice channel.
    ChannelNameVoice = "lounge";
    /// Nothing was typed.
    ChannelNameRequired = "Channel name is required.";
    /// The server refused the name.
    ChannelNameTaken = "A channel with that name already exists.";
    /// A field.
    ChannelTopic = "Topic";
    /// After the label of a field that may stay empty.
    ChannelOptional = "(optional)";
    /// Over the types a new channel can have.
    ChannelType = "Type";
    /// Before the heading of the dialog that makes a channel.
    ChannelNewEyebrow = "New channel";
    /// The heading over the settings of a voice channel.
    ChannelVoiceLimits = "Voice limits";
    /// Under the preview of a new channel.
    ChannelSlowLater = "Slow mode is set in Edit channel once the channel exists.";
    /// The empty topic.
    ChannelTopicPlaceholder = "What is this channel about?";
    /// A field.
    ChannelCategory = "Category";
    /// Its first choice.
    ChannelNoCategory = "No category";
    /// The channel list beside the form.
    ChannelPreview = "Preview in tree";
    /// The mark of the new row there.
    ChannelPreviewNew = "NEW";
    /// The new row before it has a name.
    ChannelPreviewUnnamed = "new-channel";
    /// Under the preview.
    ChannelPreviewLands = "Lands last in its group. Drag it in the tree to move it.";
    /// The server did not make it.
    ChannelCreateFailed = "Couldn't create the channel. Try again.";
    /// A change to a channel or a category that is not there any more.
    ChangeGone = "It was deleted, or you no longer have access to it.";
    /// The menu entry that opens the settings of a channel (UI-110).
    ChannelEdit = "Edit channel";
    /// The window was to close with changes in that part.
    ChannelForumUnsaved = "The forum settings are not saved. Close again to drop them.";
    /// A setting, and what it does.
    ChannelSlowMode = "Slow mode";
    /// Slow mode.
    ChannelSlowModeHint =
        "How long people wait between messages. People who can manage messages don't wait.";
    /// A choice of it.
    ChannelSlowOff = "Off";
    /// A choice: `{count}`.
    ChannelSlowSeconds = "{count} seconds";
    /// 60 seconds.
    ChannelSlowMinute = "1 minute";
    /// A choice: `{count}`.
    ChannelSlowMinutes = "{count} minutes";
    /// 3600 seconds.
    ChannelSlowHour = "1 hour";
    /// A choice: `{count}`.
    ChannelSlowHours = "{count} hours";
    /// A setting, and what it does.
    ChannelNsfw = "Age-restricted";
    /// Age-restricted.
    ChannelNsfwHint = "People must agree once before they see it";
    /// A setting of a voice channel, and what it does.
    ChannelUserLimit = "User limit";
    /// User limit.
    ChannelUserLimitHint = "0 is no limit";
    /// A setting of a voice channel, and what it does.
    ChannelVideoLimit = "Video limit";
    /// Video limit.
    ChannelVideoLimitHint = "Cameras and shared screens at the same time, 0 is no limit";
    /// What was typed is no such number: `{max}`.
    ChannelLimitRange = "A limit is a number from 0 to {max}.";
    /// A setting of a voice channel, and what it does.
    ChannelTextChat = "Text chat beside the call";
    /// Its choice.
    ChannelTextChatHint = "Off hides the chat. Old messages are kept.";
    /// A choice of it.
    ChannelTextChatFollow = "Same as the server";
    /// A choice of it.
    ChannelTextChatOn = "On";
    /// A choice of it.
    ChannelTextChatOff = "Off";
    /// A setting of a voice channel, and what it does.
    ChannelPasswordLabel = "Password";
    /// It has none.
    ChannelPasswordHint = "Asked before joining";
    /// It has one.
    ChannelPasswordIsSet = "Password is set";
    /// While one is typed.
    ChannelPasswordTyping =
        "People enter it the first time they join, then not again until it changes. People who can manage channels are never asked.";
    /// It goes with the next save.
    ChannelPasswordGone = "The password will be removed when you save";
    /// A button: type the first one.
    ChannelPasswordSet = "Set password";
    /// A button: type another.
    ChannelPasswordChange = "Change";
    /// A button.
    ChannelPasswordRemove = "Remove";
    /// A button: leave it as it is.
    ChannelPasswordKeep = "Keep as it is";
    /// A setting of a voice channel, and what it does.
    ChannelJoinToCreate = "Join to create";
    /// Join to create.
    ChannelJoinToCreateHint = "Whoever joins gets a voice room of their own";
    /// The button.
    ChannelSave = "Save";
    /// The server did not take the settings.
    ChannelUpdateFailed = "Couldn't save the channel. Nothing was changed. Try again.";
    /// The mark of a voice channel with "Join to create" (UI-114).
    RoomCreateMark = "Create";
    /// That mark on hover.
    RoomCreateHint = "Join to create — joining opens your own voice room";
    /// The mark of a voice room somebody made that way.
    RoomTempMark = "Temp";
    /// That mark on hover.
    RoomTempHint = "Temporary room — deleted once it has been empty for 30 seconds";
    /// The menu entry that changes the user's own room.
    RoomEdit = "Edit room";
    /// Its dialog.
    RoomEditTitle = "Edit room";
    /// The server did not take the change.
    RoomUpdateFailed = "Couldn't save the room. Nothing was changed. Try again.";
    /// The menu entry, the question's title and its button.
    ChannelDelete = "Delete channel";
    /// The question: `{channel}`.
    ChannelDeleteWarning =
        "Delete {channel} for everyone? This can't be undone and all its messages are deleted. To keep them, archive the channel in the admin panel instead.";
    /// The server did not remove it.
    ChannelDeleteFailed = "Couldn't delete the channel. It is still there. Try again.";
    /// A server without a channel (UI-113).
    ChannelsEmpty = "No channels yet";
    /// Under it, for someone who cannot make one.
    ChannelsEmptyHint = "Ask a moderator to create a channel";
}
