//! Watching a shared screen. The texts are the current client's
//! (J3vb/OwnCord `Client/src/i18n/voice.ts`, AGPL-3.0).

keys! {
    /// How loud something plays, or how large a picture is.
    Percent = "{percent}%";
    /// The size of what is sent, before its pictures are counted.
    WatchHeight = "{height}p";
    /// The size and the pictures a second of what is sent.
    WatchQuality = "{height}p \u{b7} {fps} fps";
    /// In the list of how a watched screen arrives: its size.
    StreamSize = "Resolution";
    /// In it: its pictures a second.
    StreamRate = "Frame rate";
    /// In it: its bits a second.
    StreamBitrate = "Bitrate";
    /// In it: the video format it is sent in.
    StreamCodec = "Codec";
    /// In it: what gets lost on the way.
    StreamLoss = "Packet loss";
    /// A bit rate from one Mbps up.
    StreamMbps = "{mbps} Mbps";
    /// Who watches.
    WatchViewers = "Watching: {names}";
    /// Who watches, when there are many.
    WatchViewersMore = "Watching: {names} and {count} more";
    /// On a watched screen whose owner stopped sharing.
    WatchEnded = "{name} ended the stream";
    /// In a person's volume menu: how loud the music they share plays.
    VolumeMusic = "Music volume";
    /// The same for the sound of their screen.
    VolumeStream = "Stream volume";
    /// In the menu of a tile or a person: how loud `{name}` speaks here.
    TileVoiceOf = "{name}'s voice";
    /// Mutes `{name}` on this device.
    TileMuteForMe = "Mute {name} for me";
    /// Mutes the sound of a shared screen on this device.
    TileMuteStream = "Mute stream";
    /// Ends that.
    TileUnmuteStream = "Unmute stream";
    /// Ends the mini player: the call shows again.
    MiniReturn = "Return to stream";
    /// Shows the whole picture again.
    ZoomReset = "Reset";
    /// What the small map of a zoomed screen does.
    ZoomNavigate = "Stream overview. Drag to move, or use the arrow keys. Shift moves further.";
}
