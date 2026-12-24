//! The member list, typing, moderation and room status.

keys! {
    /// The member list's title.
    MembersHeading = "Members";
    /// The heading over the banned members, for who may unban them.
    MembersBanned = "Banned";
    /// Lifts a ban.
    MemberUnban = "Unban";
    /// A role group's header: "{role} — {count}" (UI-13).
    MembersRoleGroup = "{role} \u{2014} {count}";
    /// "Online — {count}".
    MembersOnlineGroup = "Online \u{2014} {count}";
    /// "Offline — {count}".
    MembersOfflineGroup = "Offline \u{2014} {count}";
    /// The handle on the list's left edge (UI-177).
    MembersResize = "Resize member list";
    /// The member list while the server that has it cannot be reached.
    MembersNotLoaded = "The member list shows once you are connected.";
    /// A member's game line: "Playing {game}".
    MemberPlaying = "Playing {game}";
    /// "Listening to {song}".
    MemberListening = "Listening to {song}";
    /// "In {room}": the voice channel a member is in, on their second line or
    /// as the speaker icon's tooltip.
    MemberInRoom = "In {room}";
    /// The button that joins them there.
    MemberJoin = "Join";
    /// The button in the list's title bar and the field it opens (UI-86).
    MembersSearch = "Search members";
    /// The cross beside the field.
    MembersSearchClose = "Close search";
    /// The list when the search finds nobody.
    MembersSearchEmpty = "No members match your search";
    /// "Moderation" (a person's menu in voice, UI-64).
    ModeratorHeading = "Moderation";
    /// "Server mute".
    ModeratorMute = "Server mute";
    /// "Server unmute".
    ModeratorUnmute = "Server unmute";
    /// "Server deafen".
    ModeratorDeafen = "Server deafen";
    /// "Server undeafen".
    ModeratorUndeafen = "Server undeafen";
    /// "Move to".
    ModeratorMoveTo = "Move to";
    /// "Disconnect".
    ModeratorDisconnect = "Disconnect";
    /// Why the lines are grey while the connection is won back.
    ModeratorReconnecting = "Reconnecting. These work again once you are connected.";
    /// Why the lines are grey without a connection.
    ModeratorNotConnected = "Not connected. These need a connection to the server.";
    /// The lock behind the name of a voice channel with a password.
    RoomLocked = "Password protected";
    /// The AFK channel's tooltip.
    RoomAfkHint = "AFK channel: people who are idle are moved here and can only listen";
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
    TypingOne = "{name} is typing…";
    /// "{first} and {second} are typing…".
    TypingTwo = "{first} and {second} are typing…";
    /// "{first}, {second}, and {third} are typing…".
    TypingThree = "{first}, {second}, and {third} are typing…";
    /// "Several people are typing…".
    TypingMany = "Several people are typing…";
    /// A typist whose name is not known yet.
    TypingSomeone = "Someone";
}
