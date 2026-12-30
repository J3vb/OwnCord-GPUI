//! The member list, typing, moderation and room status.

keys! {
    /// The member list's title.
    MembersHeading = "Buddies";
    /// Beside it: how many are not offline, of how many.
    MembersCount = "{online}/{total}";
    /// The heading over the banned members, for who may unban them.
    MembersBanned = "BANNED";
    /// Lifts a ban.
    MemberUnban = "Unban";
    /// The groups' headers (UI-13): who plays a game, whatever their status.
    MembersInGame = "In game — {count}";
    /// Who is online.
    MembersOnline = "Online — {count}";
    /// Who is idle.
    MembersAway = "Away — {count}";
    /// Who is not to be disturbed.
    MembersDnd = "Do not disturb — {count}";
    /// Who is offline or invisible.
    MembersOffline = "Offline — {count}";
    /// The handle on the list's left edge (UI-177).
    MembersResize = "Resize member list";
    /// The member list while the server that has it cannot be reached.
    MembersNotLoaded = "The member list shows once you are connected.";
    /// A member's game line: "Playing {game}".
    MemberPlaying = "Playing {game}";
    /// "Listening to {song}".
    MemberListening = "Listening to {song}";
    /// The tooltip of the speaker on the row of a member in a voice channel.
    MemberInRoom = "In {room}";
    /// The field above the list (UI-86).
    MembersSearch = "Search members";
    /// The list when the search finds nobody.
    MembersSearchEmpty = "No members match your search";
    /// "Moderation" (a person's menu in voice, UI-64).
    ModeratorHeading = "Moderation";
    /// "Server mute".
    ModeratorMute = "Server Mute";
    /// "Server unmute".
    ModeratorUnmute = "Server Unmute";
    /// "Server deafen".
    ModeratorDeafen = "Server Deafen";
    /// "Server undeafen".
    ModeratorUndeafen = "Server Undeafen";
    /// "Move to".
    ModeratorMoveTo = "Move to";
    /// "Disconnect".
    ModeratorDisconnect = "Disconnect";
    /// Why the lines are grey while the connection is won back.
    ModeratorReconnecting = "Reconnecting. Voice moderation comes back once you are connected.";
    /// Why the lines are grey without a connection.
    ModeratorNotConnected = "Not connected. Voice moderation needs a connection to the server.";
    /// The lock behind the name of a voice channel with a password.
    RoomLocked = "Password protected";
    /// The mark of the AFK channel.
    RoomAfk = "AFK";
    /// Its tooltip.
    RoomAfkHint = "AFK channel — idle members are moved here and can only listen";
    /// "Set a channel status" (voice channel without one, UI-65).
    RoomStatusSet = "Set a channel status";
    /// Its tooltip.
    RoomStatusSetTip = "Set a status everyone sees under this channel";
    /// "{text} (set by {name})".
    RoomStatusBy = "{text} (set by {name})";
    /// "Channel status" (the empty field).
    RoomStatusPlaceholder = "Channel status";
    /// What Enter and Escape do in the status field.
    RoomStatusHint = "Enter to save, Esc to cancel. Leave it empty to clear.";
    /// "{name} is typing…".
    TypingOne = "{name} is typing...";
    /// "{first} and {second} are typing…".
    TypingTwo = "{first} and {second} are typing...";
    /// "{first}, {second}, and {third} are typing…".
    TypingThree = "{first}, {second}, and {third} are typing...";
    /// "Several people are typing…".
    TypingMany = "Several people are typing...";
    /// A typist whose name is not known yet.
    TypingSomeone = "Someone";
    /// The entry of a member's menu that times them out, over the lengths.
    MemberTimeout = "Timeout";
    /// A length of a timeout in a member's menu.
    MemberTimeout60s = "60 Seconds";
    /// A length of a timeout in a member's menu.
    MemberTimeout5m = "5 Minutes";
    /// A length of a timeout in a member's menu.
    MemberTimeout10m = "10 Minutes";
    /// A length of a timeout in a member's menu.
    MemberTimeout1h = "1 Hour";
    /// A length of a timeout in a member's menu.
    MemberTimeout1d = "1 Day";
    /// A length of a timeout in a member's menu.
    MemberTimeout1w = "1 Week";
    /// Somebody was timed out from their profile or menu.
    ModTimedOutMember = "Timed out {username} ({length})";
    /// A timeout was lifted.
    ModTimeoutRemoved = "Removed {username}'s timeout";
    /// There was no timeout to lift.
    ModNotTimedOut = "{username} is not timed out";
    /// A member was signed out on every device.
    ModForcedLogout = "Forced {username} to log out";
    /// A member was warned.
    ModWarned = "Warned {username}.";
    /// A warning was not sent.
    ModWarnFailed = "Could not send the warning. Try again.";
    /// A timeout was not given.
    ModTimeoutFailed = "Failed to time out member";
    /// A timeout was not lifted.
    ModTimeoutEndFailed = "Failed to remove timeout";
    /// A member was not signed out.
    ModLogoutFailed = "Failed to force logout";
    /// A member was not banned.
    ModBanFailed = "Failed to ban member";
    /// A ban was not lifted.
    ModUnbanFailed = "Failed to unban member";
    /// A role was not given.
    ModRoleAddFailed = "Failed to add role";
    /// A role was not taken away.
    ModRoleRemoveFailed = "Failed to remove role";
    /// A nickname was not changed.
    ModNicknameFailed = "Could not change the nickname. Try again.";
    /// The entry that ends a timeout.
    MemberRemoveTimeout = "Remove Timeout";
    /// The entry that signs a member out on every device.
    MemberForceLogout = "Force Logout";
}
