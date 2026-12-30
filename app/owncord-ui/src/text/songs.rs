//! Sharing the song that plays, word for word as in J3vb/OwnCord (AGPL-3.0)
//! `Client/src/i18n/listeningDetails.ts`. The switch of a player is
//! [`Key::GameShow`](super::Key::GameShow).

keys! {
    /// The setting.
    ShareMusic = "Share the music you're listening to";
    /// What it does.
    ShareMusicDesc =
        "Show other members the song you are listening to. While this is on, OwnCord asks this computer which media player is playing and sends only the song's title, artist and player name. While it is off, nothing is checked or sent.";
    /// What was found.
    SongDetected = "Detected now: {title} on {player}";
    /// Nothing was found.
    SongNone = "No music detected";
    /// The server's switch is off.
    SongServerOff = "Music activity is turned off on this server.";
    /// The heading over the list.
    YourPlayers = "Your players";
    /// What the list is.
    YourPlayersDesc =
        "The media players seen on this computer. Turn Show to others off to never show songs from a player. Web browsers are never shown. These choices stay on this computer.";
    /// The list has no player.
    YourPlayersEmpty = "No players yet. A player shows up here once it has played a song.";
}
