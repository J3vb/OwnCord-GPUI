//! Changing the server's channels and categories. The texts are those of
//! J3vb/OwnCord (AGPL-3.0): `Client/src/i18n/shell.ts`.

keys! {
    /// The menu entry, the dialog's title and its button (UI-111).
    CategoryCreate = "Create Category";
    /// The same for another name.
    CategoryRename = "Rename Category";
    /// The same for removing one.
    CategoryDelete = "Delete Category";
    /// The menu's order entries.
    CategoryMoveUp = "Move Category Up";
    /// Down.
    CategoryMoveDown = "Move Category Down";
    /// The field's label.
    CategoryName = "Category name";
    /// The empty field.
    CategoryNamePlaceholder = "New category";
    /// Nothing was typed.
    CategoryNameRequired = "Enter a category name";
    /// More than `{max}` characters.
    CategoryNameTooLong = "Use at most {max} characters.";
    /// The server has one of that name.
    CategoryNameTaken = "A category with that name already exists";
    /// The server did not make it.
    CategoryCreateFailed = "Failed to create category";
    /// The server did not rename it.
    CategoryRenameFailed = "Failed to rename category";
    /// The server did not remove it.
    CategoryDeleteFailed = "Failed to delete category";
    /// The server did not move it.
    CategoryOrderFailed = "Failed to save category order";
    /// Another manager was first.
    CategoryListChanged = "The category list changed. Showing the latest order.";
    /// What deleting `{category}` does.
    CategoryDeleteWarning =
        "Delete the category {category}? Its channels move to no category. No channels or messages are deleted.";
    /// A channel's menu: one place up in its group.
    ChannelMoveUp = "Move Up";
    /// One place down.
    ChannelMoveDown = "Move Down";
    /// The server did not take a channel's new place.
    ChannelMoveFailed = "Failed to move channel";
    /// The menu entry and the "+" that open the dialog.
    ChannelCreateMenu = "Create Channel";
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
    ChannelNameRequired = "Channel name is required";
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
    ChannelVoiceLimits = "Voice Limits";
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
    ChannelCreateFailed = "Failed to create channel";
    /// A change to a channel or a category that is not there any more.
    ChangeGone = "That item no longer exists.";
    /// The menu entry that opens the settings of a channel (UI-110).
    ChannelEdit = "Edit Channel";
    /// The window was to close with changes in that part.
    ChannelForumUnsaved = "Forum settings have unsaved changes. Save them with Save forum settings, or close again to discard them.";
    /// A setting, and what it does.
    ChannelSlowMode = "Slow Mode";
    /// Slow mode.
    ChannelSlowModeHint = "Members must wait this long between messages. Holders of Manage Messages are exempt.";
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
    ChannelNsfw = "Age-restricted (NSFW)";
    /// Age-restricted.
    ChannelNsfwHint = "Each member must agree before the channel's messages, images and files load; the server withholds them until then. The channel is marked in the sidebar.";
    /// A setting of a voice channel, and what it does.
    ChannelUserLimit = "User Limit";
    /// User limit.
    ChannelUserLimitHint = "How many members may be connected at once. 0 = only the server's largest-room limit.";
    /// A setting of a voice channel, and what it does.
    ChannelVideoLimit = "Video Limit";
    /// Video limit.
    ChannelVideoLimitHint = "How many may have a camera or screen share on at once. 0 = unlimited.";
    /// What was typed is no such number: `{max}`.
    ChannelLimitRange = "A limit is a number from 0 to {max}.";
    /// A setting of a voice channel, and what it does.
    ChannelTextChat = "Text Chat";
    /// Its choice.
    ChannelTextChatHint = "Off hides this channel's chat and refuses new messages. Old ones are kept.";
    /// A choice of it.
    ChannelTextChatFollow = "Follow the server setting";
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
    ChannelPasswordTyping = "Members enter it the first time they join, then not again until it changes. Leave empty for no password. Admins and channel managers are never asked.";
    /// It goes with the next save.
    ChannelPasswordGone = "The password will be removed when you save.";
    /// A button: type the first one.
    ChannelPasswordSet = "Set password";
    /// A button: type another.
    ChannelPasswordChange = "Change";
    /// A button.
    ChannelPasswordRemove = "Remove";
    /// A button: leave it as it is.
    ChannelPasswordKeep = "Keep current";
    /// A setting of a voice channel, and what it does.
    ChannelJoinToCreate = "Join to create";
    /// Join to create.
    ChannelJoinToCreateHint = "Joining this channel opens the member's own temporary room next to it. The room is deleted once it has been empty for 30 seconds.";
    /// The button.
    ChannelSave = "Save Changes";
    /// The server did not take the settings.
    ChannelUpdateFailed = "Failed to update channel";
    /// The mark of a voice channel with "Join to create" (UI-114).
    RoomCreateMark = "Create";
    /// That mark on hover.
    RoomCreateHint = "Join to create — joining opens your own voice room";
    /// The mark of a voice room somebody made that way.
    RoomTempMark = "Temp";
    /// That mark on hover.
    RoomTempHint = "Temporary room — deleted once it has been empty for 30 seconds";
    /// The menu entry that changes the user's own room.
    RoomEdit = "Edit Room";
    /// Its dialog.
    RoomEditTitle = "Edit Your Room";
    /// The server did not take the change.
    RoomUpdateFailed = "Could not update the room";
    /// The menu entry, the question's title and its button.
    ChannelDelete = "Delete Channel";
    /// The question: `{channel}`.
    ChannelDeleteWarning =
        "Delete {channel} for everyone? This can't be undone and all its messages are deleted. To keep them, archive the channel in the admin panel instead.";
    /// The server did not remove it.
    ChannelDeleteFailed = "Failed to delete channel";
    /// A server without a channel (UI-113).
    ChannelsEmpty = "No channels yet";
    /// Under it, for someone who cannot make one.
    ChannelsEmptyHint = "Ask a moderator to create a channel";
}
