//! Sharing music and listening to it. The texts are the current client's
//! (J3vb/OwnCord `Client/src/i18n/music.ts` and `Client/src/i18n/voice.ts`,
//! AGPL-3.0).

keys! {
    /// The button, and the picker's title.
    MusicShare = "Share music";
    /// The button while music is shared.
    MusicStop = "Stop music";
    /// The button's short name.
    CallMusic = "Music";
    /// The picker's explanation.
    MusicHint = "Pick the app whose sound you want to share. People in the call can listen to that app only, not to your microphone or other apps.";
    /// The app plays now.
    MusicPlaying = "Playing";
    /// It does not.
    MusicQuiet = "Not playing";
    /// Until the list is there.
    MusicLooking = "Looking for apps with sound…";
    /// An empty list.
    MusicNone = "No apps with sound found. Start your music player, then refresh.";
    /// No list.
    MusicNoList = "Couldn't list the apps with sound.";
    /// Asks for the list again.
    MusicRefresh = "Refresh";
    /// Starts it.
    MusicGo = "Share";
    /// Why no music is shared.
    MusicFailed = "Couldn't share this app's sound. Try again, or pick another app.";
    /// Why no music is shared.
    MusicGone = "That app is no longer playing sound. Pick it again.";
    /// Why no music is shared.
    MusicUnsupported = "Sharing music isn't available on this system.";
    /// Why no music is shared.
    MusicNotAllowed = "You don't have permission to share music here.";
    /// On a sharer's tile and row.
    MusicSharing = "{name} is sharing music";
    /// The note on their row in the channel list.
    MusicMark = "Sharing music";
    /// The button on their row, while the user does not listen.
    MusicRowListen = "Listen";
    /// The button on their row, while the user listens.
    MusicRowListening = "Listening";
    /// The tooltip of "Listen".
    MusicListenTo = "Listen to {name}'s music";
    /// The tooltip of "Listening".
    MusicStopListeningTo = "Stop listening to {name}";
    /// While the user listens.
    MusicListening = "Listening to {name}";
    /// Starts listening.
    MusicListen = "Listen to music";
    /// Ends it.
    MusicStopListening = "Stop listening";
    /// Ends it, on the bar in the voice panel.
    MusicBarStop = "Stop";
    /// How loud it plays.
    MusicLevel = "Music \u{b7} {percent}%";
    /// Who listens.
    MusicListeners = "Listening: {names}";
    /// Who listens, when there are many.
    MusicListenersMore = "Listening: {names} and {count} more";
}
