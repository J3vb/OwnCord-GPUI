//! Profiles and the menu of a person.

keys! {
    /// "Role" (a profile's row; the heading of a row draws it in capitals).
    PersonRole = "Role";
    /// "Joined".
    PersonJoined = "Joined";
    /// "Voice".
    PersonVoice = "Voice";
    /// "Playing".
    PersonPlaying = "Playing";
    /// The voice row of somebody in no voice channel.
    PersonNoVoice = "Not in a room";
    /// The playing row without a game.
    PersonNoGame = "Nothing right now";
    /// Closes the profile beside a direct message.
    PersonPanelClose = "Close profile";
    /// The top bar's button for it.
    PersonPanelToggle = "Show user profile";
    /// "About me".
    PersonAbout = "About me";
    /// The heading of the viewer's own note about someone.
    PersonNote = "Note";
    /// The heading of that note on a profile card.
    PersonNoteMine = "Note · only you see it";
    /// The playing row of a profile with a game.
    PersonPlayingGame = "Playing {game}";
    /// The first line of a song on a profile.
    PersonListeningTo = "Listening to {player}";
    /// Under the song's title.
    PersonListeningBy = "by {artist}";
    /// The heading of when somebody joined, beside a direct message.
    PersonMemberSince = "Member Since";
    /// Takes one role from somebody.
    PersonRemoveRole = "Remove role {role}";
    /// The empty note.
    PersonNotePlaceholder = "Click to add a note";
    /// Under the note when the server did not give it.
    PersonNoteNotRead = "Couldn't load the note.";
    /// Under a note the server did not take.
    PersonNoteNotSaved = "Couldn't save the note.";
    /// The same once the profile is closed.
    PersonNoteLost = "Couldn't save your note about {name}. Your last change is lost.";
    /// Under a note over the server's limit.
    PersonNoteTooLong = "A note can be at most {max} characters.";
    /// How long someone has been a member: "1 y 9 m".
    PersonAge = "{years} y {months} m";
    /// "2 y".
    PersonAgeYears = "{years} y";
    /// "9 m".
    PersonAgeMonths = "{months} m";
    /// Below a month.
    PersonAgeNew = "under a month";
    /// "Member" (the heading of a person's menu).
    PersonMenu = "Member";
    /// "Profile".
    PersonOpenProfile = "Profile";
    /// "Mention".
    PersonMention = "Mention";
    /// Why Mention is grey.
    PersonMentionOff = "Open a text channel to mention someone";
    /// "Message".
    PersonMessage = "Message";
    /// "Call".
    PersonCall = "Call";
    /// "Join {room}": the voice channel somebody is in.
    PersonJoin = "Join {room}";
    /// "Block".
    PersonBlock = "Block";
    /// "Unblock".
    PersonUnblock = "Unblock";
    /// The button beside the roles on a profile.
    PersonChangeRoles = "Add a role";
    /// "Copy user ID".
    PersonCopyId = "Copy User ID";
    /// Why Message and Call are grey without a connection.
    PersonOffline = "You are not connected to the server right now.";
    /// Why Message and Call are grey for a blocked person.
    PersonBlockedReason = "You can't message or call someone while either of you has blocked the other.";
    /// "Block {name}?".
    PersonBlockTitle = "Block {name}?";
    /// What blocking does.
    PersonBlockBody =
        "{name} can no longer message you on this server. They are not told now, but if they message you again they will see it wasn't sent. You can unblock them later.";
    /// "Blocked {name}".
    PersonBlocked = "Blocked {name}";
    /// "Unblocked {name}".
    PersonUnblocked = "Unblocked {name}";
    /// "Couldn't block this person. They can still message you. Try again.".
    PersonBlockFailed = "Couldn't block this person. They can still message you. Try again.";
    /// "Couldn't unblock this person. They are still blocked. Try again.".
    PersonUnblockFailed = "Couldn't unblock this person. They are still blocked. Try again.";
}
