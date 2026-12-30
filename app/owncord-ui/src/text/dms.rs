//! Direct messages, groups and message requests.

keys! {
    /// "Direct".
    Direct = "Direct";
    /// "Couldn't create the DM. Try again.".
    DmCreateFailed = "Couldn't create the DM. Try again.";
    /// "You can't message this user right now."
    DmRefused = "You can't message this user right now.";
    /// "You no longer have access to this channel, or it was deleted."
    ChatChannelGone = "You no longer have access to this channel, or it was deleted.";
    /// "This conversation was closed."
    DmClosedElsewhere = "This conversation was closed.";
    /// "You're no longer in this group conversation."
    DmGroupLeft = "You're no longer in this group conversation.";
    /// "Mark as read" (a DM's menu).
    DmMarkRead = "Mark as read";
    /// "Mute conversation"
    DmMute = "Mute conversation";
    /// "Unmute conversation"
    DmUnmute = "Unmute conversation";
    /// The notice above the composer of a DM whose request may wait.
    DmWaiting = "Waiting for {name} to accept your message request.";
    /// Its second line.
    DmWaitingCalls = "Calls work once they accept.";
    /// A call button's tooltip there.
    DmWaitingCall = "{action} ({name} may not have accepted your request yet)";
    /// A DM row's mark: it rings here.
    DmMarkIncoming = "Incoming call…";
    /// A DM row's mark: somebody is in its call.
    DmMarkInCall = "In call";
    /// The call button on a person's row.
    DmPeopleCall = "Call {name}";
    /// The person of [`Self::CallNeedsAcceptance`] when their name is
    /// unknown.
    CallOtherPerson = "the other person";
    /// The second line of a DM tab while someone types.
    DmTyping = "typing…";
    /// The Direct panel with no conversation.
    DmEmpty = "No direct messages yet";
    /// The Chats tab's search field.
    DmFind = "Find a conversation";
    /// The Chats tab when no conversation answers to the search.
    DmFindNone = "No conversation found";
    /// The heading over the pinned conversations.
    DmPinned = "Pinned";
    /// The heading over the others.
    DmRecent = "Recent";
    /// The tooltip of the mark on a conversation that has a tab.
    DmHasTab = "Has a tab";
    /// The DM menu's entry that pins a conversation.
    DmPin = "Pin conversation";
    /// The DM menu's entry that unpins it.
    DmUnpin = "Unpin conversation";
    /// A pin the server did not take.
    DmPinFailed = "Couldn't pin the conversation. Try again.";
    /// An unpin the server did not take.
    DmUnpinFailed = "Couldn't unpin the conversation. It is still pinned. Try again.";
    /// The pin list is full.
    DmPinFull = "You can't pin more conversations. Unpin one first.";
    /// The Direct panel's list heading.
    DmChats = "DMs";
    /// The preview of a DM nobody wrote in.
    DmNoMessages = "No messages yet";
    /// The tooltip of a DM tab's x.
    DmCloseTab = "Close tab";
    /// The popup button that moves a DM to the main pane.
    DmOpenMain = "Open in the main chat";
    /// The popup button that folds it to its tab.
    DmMinimise = "Minimise";
    /// The "+N" menu entry that closes every hidden tab.
    DmCloseThese = "Close these tabs";
    /// The tooltip of the "+N" button.
    DmHiddenTabs = "More tabs";
    /// What an empty DM shows.
    DmStart = "This is the start of your conversation with {name}.";
    /// A DM's last line is under a minute old.
    DmAgoNow = "now";
    /// A DM's last line is minutes old.
    DmAgoMinutes = "{n}m";
    /// A DM's last line is hours old.
    DmAgoHours = "{n}h";
    /// A DM's last line is days old.
    DmAgoDays = "{n}d";
    /// A DM's last line is months old.
    DmAgoMonths = "{n}mo";
    /// A DM's last line is years old.
    DmAgoYears = "{n}y";
    /// The Direct panel's "People" tab.
    DmPeople = "People";
    /// The "Online" chip of the People tab, "Online {count}".
    DmPeopleOnline = "Online {count}";
    /// The "All" chip of the People tab, "All {count}".
    DmPeopleAll = "All {count}";
    /// The People tab's chip of those in a voice channel, "In voice {count}".
    DmPeopleVoice = "In voice {count}";
    /// The People tab's chip of those in a game, "Playing {count}".
    DmPeoplePlaying = "Playing {count}";
    /// Joins the voice channel the person of a People row is in.
    DmPeopleJoin = "Join";
    /// The People tab's search box.
    DmPeopleSearch = "Search people";
    /// The People tab when the viewer is the only member.
    DmPeopleNone = "No one else is on this server yet";
    /// Its "Online" chip when no one else is there.
    DmPeopleNoneOnline = "No one else is online";
    /// Its "In voice" chip, likewise.
    DmPeopleNoneInVoice = "No one else is in a voice channel";
    /// Its "Playing" chip, likewise.
    DmPeopleNonePlaying = "No one else is playing";
    /// A person's "Message" button.
    DmMessage = "Message";
    /// The tooltip of the popup's resize handles.
    DmResize = "Resize chat";
    /// The viewer's own name in a group row and the member panel: "You".
    GroupYou = "You";
    /// A group row's person nobody knows: "Unknown user".
    GroupUnknownUser = "Unknown user";
    /// A group without a name that everyone else left.
    GroupEmptyName = "Empty group";
    /// "{author} added {target} to the group".
    GroupAdd = "{author} added {target} to the group";
    /// "{author} removed {target} from the group".
    GroupRemove = "{author} removed {target} from the group";
    /// "{author} left the group".
    GroupLeave = "{author} left the group";
    /// "{author} changed the group name: {name}".
    GroupRename = "{author} changed the group name: {name}";
    /// "{author} removed the group name".
    GroupRenameCleared = "{author} removed the group name";
    /// "{author} changed the group icon".
    GroupIcon = "{author} changed the group icon";
    /// "{author} removed the group icon".
    GroupIconRemoved = "{author} removed the group icon";
    /// Above a group's messages, "{n} members: {names}".
    DmHeadingMembers = "{n} members: {names}";
    /// The same for a group with only the user in it.
    DmHeadingMember = "1 member: {names}";
    /// The member panel's heading, "Members: {count}".
    GroupMembersHeading = "Members: {count}";
    /// The member panel's "Add people" button.
    GroupAddPeople = "Add people";
    /// The viewer's row in the member panel, "{name} (you)".
    GroupSelf = "{name} (you)";
    /// The crown's tooltip, "Group owner".
    GroupOwnerBadge = "Group owner";
    /// The tooltip of a member's "…" button, "Actions for {name}".
    GroupMoreActions = "Actions for {name}";
    /// The owner's menu entry that removes a member.
    GroupRemoveMember = "Remove from group";
    /// The owner's menu entry that hands the group on.
    GroupMakeOwner = "Make group owner";
    /// The remove dialog's title, "Remove {name} from the group?".
    GroupRemoveTitle = "Remove {name} from the group?";
    /// The remove dialog's text.
    GroupRemoveBody =
        "{name} will be removed from {group} and won't be able to rejoin unless someone adds them back.";
    /// The remove dialog's confirm button.
    GroupRemoveConfirm = "Remove";
    /// The hand-on dialog's title, "Make {name} the group owner?".
    GroupOwnerTitle = "Make {name} the group owner?";
    /// The hand-on dialog's text.
    GroupOwnerBody =
        "{name} will be able to remove people and hand the group on. You will no longer be the owner.";
    /// The hand-on dialog's confirm button.
    GroupOwnerConfirm = "Make group owner";
    /// A full group refused an add.
    GroupErrFull = "This group is full.";
    /// An add the server refused.
    GroupErrCantAdd = "You can't add that person.";
    /// An add of someone the server does not know.
    GroupErrCantAddMissing = "That person can't be added.";
    /// A remove or hand-on the server refused.
    GroupErrNotOwner = "Only the group owner can do that.";
    /// A remove or hand-on of someone no longer in the group.
    GroupErrNotInGroup = "That person isn't in this group any more.";
    /// A change refused because the viewer is timed out.
    GroupErrTimedOut = "You're timed out and can't change this group right now.";
    /// Any other failed group change.
    GroupErrGeneric = "Something went wrong. Try again.";
    /// The DM menu's entry for a group's picture.
    DmChangeIcon = "Change group icon";
    /// The DM menu's entry that takes a group's picture away.
    DmRemoveIcon = "Remove group icon";
    /// The DM menu's "Rename group" and the rename dialog's title.
    DmRenameGroup = "Rename group";
    /// The rename dialog's line under its title.
    DmRenameHint = "Leave it empty to go back to listing the members.";
    /// The rename field's placeholder.
    DmGroupNamePlaceholder = "Group name";
    /// The rename dialog's line when the server did not take the name.
    DmRenameFailed = "Couldn't rename the group. It keeps its old name. Try again.";
    /// The rename dialog's save button.
    DmRenameSave = "Save";
    /// The hint under a one-line field, "Up to {max} characters, on one line.".
    LimitLineHint = "Up to {max} characters, on one line.";
    /// That hint once a field is full.
    LimitReached = "Limit of {max} characters reached.";
    /// A group name over the limit.
    LimitGroupNameTooLong = "Group name must be at most {max} characters.";
    /// The DM menu's entry that leaves a group.
    DmLeaveGroup = "Leave group";
    /// The DM menu's entry that closes a 1:1 DM.
    DmCloseDm = "Close DM";
    /// The leave dialog's title.
    DmLeaveTitle = "Leave this group?";
    /// The leave dialog's text for a group nobody owns.
    DmLeaveBody = "You leave {name}. You won't be able to rejoin this group.";
    /// The leave dialog's text for a group with an owner.
    DmLeaveBodyRejoin =
        "You leave {name}. You won't be able to rejoin unless someone adds you back.";
    /// The notice when leaving or closing was refused.
    DmLeaveFailed = "Couldn't leave the conversation. You are still in it. Try again.";
    /// The member picker's title when adding to a group.
    PickerAddTitle = "Add people";
    /// The member picker's line, "Select up to {max} more people to add to this group".
    PickerAddHint = "Select up to {max} more people to add to this group";
    /// The member picker's add button.
    PickerAdd = "Add";
    /// The member picker's search box.
    PickerSearch = "Search for people";
    /// The member picker with nobody to list.
    PickerNoMatches = "No one matches";
    /// The tooltip of a picked person's chip, "Remove {name}".
    PickerRemoveChip = "Remove {name}";
    /// The Direct panel's "+" button (tooltip): "New DM".
    DmNew = "New DM";
    /// The new message picker's title.
    PickerTitle = "New DM";
    /// The new message picker's line, "Select one member for a DM, or up to {max} for a group".
    PickerGroupHint = "Select one member for a DM, or up to {max} for a group";
    /// The new message picker's group name field, shown with two picks.
    PickerGroupNamePlaceholder = "Group name (optional)";
    /// The new message picker's button with one pick.
    PickerCreate = "Create DM";
    /// The new message picker's button with two or more picks, "Create group DM ({count})".
    PickerCreateGroup = "Create group DM ({count})";
    /// A group the server would not create for these people.
    DmGroupRefused =
        "One of these people can't be added right now. A pending message request can cause this.";
    /// Any other failure to create a group.
    DmCreateGroupFailed = "Couldn't create the group DM. Try again.";
    /// No answer: the group may be there.
    DmCreateGroupUnconfirmed =
        "The server did not confirm. Check your direct messages before you try again.";
    /// The Direct panel's "Requests" tab (UI-12, D-136).
    DmRequestsTab = "Requests";
    /// The Requests tab's first line.
    RequestsIntro =
        "First messages from people you haven't accepted yet. They are shown as plain text: links, images and attachments are not loaded.";
    /// The Requests tab's second line: what the choices do.
    RequestsHelp =
        "Accept trusts the sender on this server and opens your conversation with them. Ignore and Delete remove the request without telling the sender.";
    /// The Requests tab before the list was read.
    RequestsLoading = "Loading message requests…";
    /// The Requests tab when the list could not be read.
    RequestsUnavailable = "Couldn't load message requests. They load again when you reconnect.";
    /// Reads the requests again.
    RequestsRetry = "Retry";
    /// The Requests tab while the server is away.
    RequestsReconnecting = "Reconnecting. This list may be out of date.";
    /// "Accepted {name}'s request. Opening your conversation…".
    RequestAccepted = "Accepted {name}'s request. Opening your conversation…";
    /// An accept that went through while the conversation could not be read.
    RequestAcceptedNotOpen =
        "Accepted {name}'s request, but the conversation couldn't be loaded. It will be in your chats when the connection is back.";
    /// "Ignored {name}'s request.".
    RequestIgnored = "Ignored {name}'s request.";
    /// "Deleted {name}'s request.".
    RequestDeleted = "Deleted {name}'s request.";
    /// "Blocked {name} and removed their request.".
    RequestBlocked = "Blocked {name} and removed their request.";
    /// The Requests tab with no waiting request.
    RequestsEmpty = "No pending message requests.";
    /// A request whose held message has no text.
    RequestNoText = "This message has no text to preview.";
    /// A request whose sender has no name.
    RequestUnknownSender = "Unknown user";
    /// A request's Accept button.
    RequestAccept = "Accept";
    /// A request's Ignore button.
    RequestIgnore = "Ignore";
    /// A request's Delete button (it asks first).
    RequestDelete = "Delete…";
    /// A request's Block button (it asks first).
    RequestBlock = "Block…";
    /// Accept while its answer is awaited.
    RequestAccepting = "Accepting…";
    /// Ignore while its answer is awaited.
    RequestIgnoring = "Ignoring…";
    /// Delete while its answer is awaited.
    RequestDeleting = "Deleting…";
    /// Block while its answer is awaited.
    RequestBlocking = "Blocking…";
    /// A decision on a request that was handled elsewhere, "{name}".
    RequestStale =
        "{name}'s request was already handled, perhaps on another device. The list was refreshed.";
    /// A decision that did not go through, "{name}".
    RequestFailed =
        "Your choice for {name}'s request didn't go through. Check your connection and try again.";
    /// The Delete confirm's title.
    RequestDeleteTitle = "Delete this request?";
    /// The Delete confirm's text, "{name}".
    RequestDeleteBody = "The request from {name} is removed from your inbox. {name} is not told.";
    /// The Delete confirm's button.
    RequestDeleteConfirm = "Delete request";
    /// The Block confirm's title, "{name}".
    RequestBlockTitle = "Block {name}?";
    /// The Block confirm's text, "{name}".
    RequestBlockBody =
        "{name} can no longer message you on this server, and this request is removed. They are not told now, but if they message you again they will see it wasn't sent. You can unblock them later.";
    /// The Block confirm's button.
    RequestBlockConfirm = "Block";
}
