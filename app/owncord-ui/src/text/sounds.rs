//! The sounds on the Notifications page. Most texts are the current client's
//! (J3vb/OwnCord `Client/src/i18n/settingsNotificationsEntries.ts`, AGPL-3.0).

keys! {
    /// The Notifications page's sounds section.
    SettingsSoundsHeading = "Sounds";
    /// The app sounds' volume.
    SettingsSoundVolume = "App sounds volume";
    /// Its description.
    SettingsSoundVolumeDesc = "How loud OwnCord's own sounds are. 100% is the normal level, 0% is silent.";
    /// Which set of sounds plays.
    SettingsSoundStyle = "Sound style";
    /// Its description.
    SettingsSoundStyleDesc = "Classic brings back the plain tones OwnCord had before.";
    /// The musical set.
    SettingsSoundModern = "Modern";
    /// The plain set.
    SettingsSoundClassic = "Classic";
    /// The main switch of the chimes of messages.
    SettingsSoundsMessages = "Notification sounds";
    /// Its description.
    SettingsSoundsMessagesDesc = "Play sounds for notifications";
    /// The main switch of the sounds of a call that rings.
    SettingsSoundsCalls = "Incoming call sound";
    /// Its description.
    SettingsSoundsCallsDesc = "Ring when someone calls you, even with notification sounds off";
    /// The main switch of the sounds of the user's call.
    SettingsSoundsVoice = "Voice sounds";
    /// Its description.
    SettingsSoundsVoiceDesc =
        "Play a sound when someone joins or leaves your call, and when you mute or deafen";
    /// The message sound's tile.
    SettingsSoundMessage = "Message sound";
    /// What it says when the mouse rests on it.
    SettingsSoundMessageDesc = "The chime for a new message";
    /// The mention sound's tile.
    SettingsSoundMention = "Mention sound";
    /// What it says when the mouse rests on it.
    SettingsSoundMentionDesc = "The chime when a message names you";
    /// The tile of a call that rings.
    SettingsSoundRing = "Ring sound";
    /// What it says when the mouse rests on it.
    SettingsSoundRingDesc = "The chime that repeats while someone calls you";
    /// The tile of the user's own call ringing at the others.
    SettingsSoundRingback = "Ringback sound";
    /// What it says when the mouse rests on it.
    SettingsSoundRingbackDesc = "The soft tones you hear while your call rings, and when it is not answered";
    /// The tile of joins, leaves and moves.
    SettingsSoundJoinLeave = "Join and leave sounds";
    /// What it says when the mouse rests on it.
    SettingsSoundJoinLeaveDesc = "When you or someone in your call joins, leaves or is moved";
    /// The tile of mute and deafen.
    SettingsSoundMuteDeafen = "Mute and deafen sounds";
    /// What it says when the mouse rests on it.
    SettingsSoundMuteDeafenDesc = "When you mute, unmute, deafen or undeafen";
    /// The tile of the clicks around push-to-talk.
    SettingsSoundTalk = "Push-to-talk sounds";
    /// What it says when the mouse rests on it.
    SettingsSoundTalkDesc = "A quiet tick when your talk key opens and closes your mic";
    /// The tile of shared screens, and of who watches the user's own.
    SettingsSoundStream = "Stream sounds";
    /// What it says when the mouse rests on it.
    SettingsSoundStreamDesc = "When a screen share starts or ends in your call";
    /// The tile of a call dropping and coming back.
    SettingsSoundConnection = "Connection sounds";
    /// What it says when the mouse rests on it.
    SettingsSoundConnectionDesc = "When your voice connection drops and when it is back";
    /// "Play" (a tile's arrow).
    SettingsSoundPlay = "Play {sound}";
    /// "Stop" (the same, while it plays).
    SettingsSoundStop = "Stop";
}
