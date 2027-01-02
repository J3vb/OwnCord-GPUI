//! Voice channels: the panel, the microphone, volumes, the call password and the connection.

keys! {
    /// "Mute".
    Mute = "Mute";
    /// "Deafen".
    Deafen = "Deafen";
    /// The push-to-talk key, as the desktop lists it.
    PushToTalk = "Push to talk";
    /// "Unmute" (the mic button while muted).
    Unmute = "Unmute";
    /// "Undeafen" (the deafen button while deafened).
    Undeafen = "Undeafen";
    /// The mic button under a moderator's mute.
    MutedByModerator = "You were muted by a moderator";
    /// The mic button in the AFK channel.
    MicAfkLocked = "You can't speak in the AFK channel";
    /// The mic button without the right to speak in the channel.
    MicNotAllowed = "You don't have permission to speak here";
    /// The mic button while no microphone works.
    MicListenOnly = "Listening only — no microphone access";
    /// In the voice panel while no microphone works: tries it once more.
    MicGrant = "Grant Microphone";
    /// The same button meanwhile.
    MicRequesting = "Requesting...";
    /// Below that button.
    MicListenOnlyHint =
        "You joined without a microphone. Grant microphone access, or check that a microphone is connected and not in use by another app.";
    /// The same after a try that did not help.
    MicStillBlocked =
        "The microphone is still unavailable. This app cannot change it — allow microphone access for OwnCord in your system settings, and check that the device is connected and free.";
    /// The mic button while push-to-talk keeps the microphone closed.
    MicWaitsForKey = "Push-to-talk — hold your key to talk";
    /// The microphone of a user who deafened themselves.
    MicDeafened = "Your mic is off while you're deafened";
    /// The toast in a call whose push-to-talk has no key that can be seen.
    TalkNotWorking =
        "Push to talk is not working, so your microphone opens when you speak. Look in Settings > Keybinds.";
    /// The deafen button under a moderator's deafen.
    DeafenedByModerator = "You were deafened by a moderator";
    /// The card of the input device.
    VoiceMicrophone = "Microphone";
    /// The card of the output device.
    VoiceSpeakers = "Speakers";
    /// What opens the microphone: speaking or a key.
    MicInputMode = "Input mode";
    /// The input mode that opens the microphone on speech.
    MicModeVoice = "Voice activity";
    /// Push-to-talk is on without a key.
    MicModeNoKey =
        "Push to talk has no key yet, so your microphone still opens when you speak. Pick a key in Settings > Keybinds.";
    /// Push-to-talk is on where no key can be seen.
    MicModeUnseen =
        "Push to talk cannot see your key on this desktop now, so your microphone still opens when you speak. Look in Settings > Keybinds.";
    /// The microphone settings' first heading (UI-60).
    MicSensitivityHeading = "Input sensitivity";
    /// When the microphone opens.
    MicAutoSensitivity = "Automatically determine input sensitivity";
    /// A refused join: the channel has no room.
    VoiceChannelFull = "That voice channel is full";
    /// A refused join: the user may not join.
    VoiceJoinForbidden = "You don't have permission to do that.";
    /// A refused join, for any other reason.
    VoiceJoinRefused = "Couldn't join voice. Try again.";
    /// A refused join: a timeout runs.
    VoiceTimedOut = "You're timed out";
    /// The same, when the client knows until when.
    VoiceTimedOutUntil = "You can't join voice until {time}";
    /// A refused join: the new-member wait runs.
    VoiceNewMember = "New members wait a few minutes before they can do this.";
    /// The same, when the client knows until when.
    VoiceNewMemberUntil = "New members can join voice at {time}";
    /// A refused join, camera or share: the server's voice is off or down.
    VoiceUnavailable = "Voice is not available on this server right now.";
    /// The channel is no longer there, or takes nobody in any more.
    VoiceChannelGone = "This voice channel was deleted or archived.";
    /// A join refused because the keyring did not give the identity key.
    VoiceIdentityUnavailable =
        "Couldn't get your voice key from your system's password store. Unlock it, then join again.";
    /// The dialog of a join on a PC without a password store (UI-185).
    CallKeyTitle = "A key for your calls";
    /// Why it asks.
    CallKeyWhy =
        "Calls are encrypted with a key of your own. This PC has no password store to keep it in.";
    /// What can be done about it, and what that means.
    CallKeyFile =
        "OwnCord can keep it in a locked file instead. Anyone who can open your files could then open it.";
    /// Its button that chooses the file; the join goes on.
    CallKeyKeep = "Keep it in a file and join";
    /// The file could not be made.
    CallKeyFailed = "Couldn't make the file. Try again.";
    /// A join refused because the saved identity key does not parse.
    VoiceIdentityDamaged =
        "Your saved voice key is damaged. Remove this server and add it again to get a new one.";
    /// The server ended the call.
    VoiceKicked = "You were disconnected from voice";
    /// A moderator ended the call.
    VoiceKickedByModerator = "You were disconnected from voice";
    /// The user lost the right to be in the channel of the call.
    VoiceNoLongerAllowed = "You no longer have permission to be in that voice channel.";
    /// A call lost with the connection found its channel full.
    VoiceLostFull = "You were disconnected from voice, and the channel is full now.";
    /// A call lost with the connection found a password on its channel.
    VoiceLostPassword =
        "You were disconnected from voice. The channel asks for a password now: join it again.";
    /// The connection was away for too long, or the PC slept.
    VoiceEndedAway =
        "You left the voice channel because you were offline for more than 5 minutes.";
    /// The call goes on on another device of the account.
    VoiceElsewhere = "Your call moved to another device.";
    /// Moved to `{channel}` for being idle.
    VoiceMovedAfk = "Moved to {channel} because you were idle";
    /// `{name}` moved the user to `{channel}`.
    VoiceMovedBy = "{name} moved you to {channel}";
    /// Moved to `{channel}`.
    VoiceMoved = "You were moved to {channel}";
    /// The AFK channel when its name is unknown.
    VoiceAfkUnnamed = "the AFK channel";
    /// The microphone in use went away.
    VoiceInputSwitched = "Audio device disconnected — switched to default";
    /// The speakers in use went away.
    VoiceOutputSwitched = "Audio output device disconnected — switched to default";
    /// No microphone is connected.
    VoiceNoInput = "No audio input device available";
    /// No speakers are connected.
    VoiceNoOutput = "No speakers or headphones were found.";
    /// The microphone does not open.
    VoiceInputFailed =
        "Couldn't open the microphone. Pick another one in Settings > Voice & video.";
    /// The speakers do not open.
    VoiceOutputFailed = "Couldn't open the speakers. Pick others in Settings > Voice & video.";
    /// The microphone could not be sent to the call.
    VoiceMicNotSent = "Couldn't send your microphone to the call. Trying again.";
    /// The level the microphone opens at: `{db}`.
    MicDecibels = "{db} dB";
    /// That level before the client knows it.
    MicDecibelsUnknown = "\u{2013} dB";
    /// The level bar is empty: muted in a call.
    MicLevelMuted = "Your microphone is muted in the call. Unmute to see its level.";
    /// The level bar is empty: nothing comes from the microphone.
    MicLevelNone = "No input";
    /// Under the level bar: the microphone picks something up.
    MicLevelHeard = "Hearing you";
    /// The microphone settings' second heading.
    MicProcessingHeading = "Voice processing";
    /// Noise suppression.
    MicNoise = "Noise suppression";
    /// Its explanation.
    MicNoiseDesc = "Strong also removes keyboard, pets and other sounds that are not speech";
    /// The usual amount.
    MicNoiseNormal = "Normal";
    /// Everything that is not speech.
    MicNoiseStrong = "Strong";
    /// The microphone test.
    MicTest = "Mic test";
    /// Its explanation.
    MicTestDesc =
        "Hear yourself the way others will, through your output device. Use headphones to avoid echo.";
    /// Starts it.
    MicTestStart = "Let's check";
    /// Ends it.
    MicTestStop = "Stop testing";
    /// It does not run in a call.
    MicTestInCall = "Leave the voice channel to test your mic.";
    /// No device for it.
    MicTestFailed = "The mic test could not start.";
    /// More soft words get through.
    MicSoftSpeech = "Let more soft speech through";
    /// Its explanation.
    MicSoftSpeechDesc =
        "Used with Enhanced noise suppression in Voice activity. A soft \"hmm\" or \"yes\" gets through more often. Turn it off if coughs or other short sounds get through too much.";
    /// How far the sent voice runs behind the voice gate.
    MicBuffer = "Voice buffer";
    /// Its explanation.
    MicBufferDesc =
        "Used with Enhanced noise suppression in Voice activity. A longer buffer can preserve the start of short words and adds microphone delay.";
    /// Its value: `{ms}`.
    MicBufferValue = "{ms} ms";
    /// Echo cancellation.
    MicEcho = "Echo cancellation";
    /// Its explanation.
    MicEchoDesc = "Reduce echo from speakers feeding back into microphone";
    /// Automatic gain control.
    MicAutoGain = "Automatic gain control";
    /// Its explanation.
    MicAutoGainDesc = "Automatically adjust microphone volume";
    /// The volume menu's reset row (UI-57).
    VolumeReset = "Reset Volume";
    /// How loud somebody is.
    VolumeUser = "User Volume: {percent}%";
    /// Its mute switch.
    VolumeMuteForMe = "Mute";
    /// A participant muted on this device only.
    ParticipantMutedForYou = "Muted for you";
    /// The voice password dialog's title (UI-59).
    VoicePasswordTitle = "Password required";
    /// Its explanation: `{channel}`.
    VoicePasswordHelp = "{channel} is protected by a password. Enter it to join.";
    /// The lock beside the name of a voice channel.
    VoicePasswordProtected = "Password protected";
    /// The field's label.
    VoicePasswordField = "Password";
    /// Its main button.
    VoicePasswordJoin = "Join";
    /// The password was wrong.
    VoicePasswordWrong = "Wrong password";
    /// The server takes no more tries for a while.
    VoicePasswordTooMany = "Too many tries, wait a minute";
    /// A voice channel whose name is not known.
    VoiceChannelUnnamed = "another voice channel";
    /// A join got no answer.
    VoiceJoinNoAnswer = "Could not join voice: the server did not answer. Try again.";
    /// The top bar's ping in words (UI-58): `{ms}`, `{quality}`.
    CallPingQuality = "Ping {ms} ms. Quality: {quality}";
    /// Call quality "Good".
    QualityGood = "Good";
    /// Call quality "Fair".
    QualityFair = "Fair";
    /// Call quality "Poor".
    QualityPoor = "Poor";
    /// Call quality "Bad".
    QualityBad = "Bad";
    /// The voice panel's ping, which opens the connection card (UI-66).
    LinkOpen = "Connection quality";
    /// The connection card's title.
    LinkTitle = "Connection";
    /// After the big ping.
    LinkPing = "ms ping";
    /// The graph's left edge.
    LinkHistory = "Last 2 minutes";
    /// The graph's right edge.
    LinkNow = "now";
    /// What this client sends.
    LinkUpload = "Upload";
    /// What this client receives.
    LinkDownload = "Download";
    /// A direction that carries nothing now.
    LinkIdle = "Idle";
    /// One packet so far.
    LinkOnePacket = "1 packet";
    /// Packets so far: `{count}`.
    LinkPackets = "{count} packets";
    /// No packet so far.
    LinkNoPackets = "no packets";
    /// Before the totals.
    LinkSession = "This session";
    /// The Room Info block's title (UI-66): `{name}`, in capitals.
    RoomInfoTitle = "Info \u{b7} {name}";
    /// The row of how many people are in it.
    RoomInfoUsers = "Users";
    /// People in a channel with a limit: `{count}`, `{max}`.
    RoomInfoUsersOf = "{count} / {max}";
    /// How many are in a voice channel with a limit, on hover: `{connected}`,
    /// `{max}`.
    RoomCountTip = "{connected} of {max} connected";
    /// The time on a voice channel's row, on hover.
    RoomTimerTip = "Time since someone joined this channel";
    /// Why a voice channel cannot be joined: no connection.
    VoiceNotConnected = "Not connected";
    /// The channel's name in the voice panel, on hover.
    VoiceGoToCall = "Go to the call";
    /// The row of the microphone's sound.
    RoomInfoAudio = "Audio";
    /// The server's name for the least data.
    RoomInfoAudioLow = "Low";
    /// The server's name for the default sound.
    RoomInfoAudioMedium = "Medium";
    /// The server's name for the best sound.
    RoomInfoAudioHigh = "High";
    /// A bit rate: `{kbps}`.
    RoomInfoKbps = "{kbps} kbps";
    /// No sound setting came.
    RoomInfoNotKnown = "Not known";
    /// The row of the connection's quality.
    RoomInfoQuality = "Quality";
    /// Lost audio: `{percent}`.
    RoomInfoLoss = "{percent}% loss";
    /// No quality yet.
    RoomInfoNotMeasured = "Not measured";
    /// The row of who shows what.
    RoomInfoStreams = "Streams";
    /// Nobody shows anything.
    RoomInfoNoStreams = "None";
    /// Somebody's screen: `{name}`.
    RoomInfoScreen = "{name} \u{b7} screen";
    /// Somebody's camera: `{name}`.
    RoomInfoCamera = "{name} \u{b7} camera";
    /// Somebody's shared music: `{name}`.
    RoomInfoMusic = "{name} \u{b7} music";
    /// The user among the streams.
    RoomInfoYou = "You";
    /// A voice participant a moderator muted (UI-56).
    ParticipantMutedByModerator = "Muted by a moderator";
    /// A voice participant a moderator deafened.
    ParticipantDeafenedByModerator = "Deafened by a moderator";
    /// A voice participant who deafened themselves.
    ParticipantDeafened = "Deafened";
    /// "Voice Connected" (voice panel row 1, UI-11).
    VoiceConnected = "Voice Connected";
    /// "Connecting…": the join or the room is on its way.
    VoiceConnecting = "Connecting…";
    /// Joining, and whoever holds the call's key does not answer: `{name}`.
    VoiceWaiting = "Waiting for {name}'s connection…";
    /// "Securing…": in the room, the call key not in use yet.
    VoiceSecuring = "Securing…";
    /// "Reconnecting…".
    VoiceReconnecting = "Reconnecting…";
    /// The same in the voice panel.
    VoicePanelReconnecting = "Reconnecting voice…";
    /// The room could not be joined.
    VoiceJoinFailed = "Failed to join voice — connection error";
    /// The room was lost and could not be joined again.
    VoiceLost = "Voice connection lost — failed to reconnect";
    /// End-to-end encryption could not be set up.
    VoiceNotSecured = "Couldn't secure the voice call — no encryption key arrived. Try joining again.";
    /// The media server ended the call.
    VoiceDisconnected = "Voice connection lost — disconnected";
    /// "Secured" (the chip).
    VoiceSecured = "Secured";
    /// "End-to-end encrypted" (the chip's tooltip).
    VoiceSecuredTooltip = "End-to-end encrypted";
    /// "{ms} ms" (the ping).
    VoicePing = "{ms} ms";
    /// The ping in the voice panel.
    VoicePanelPing = "{ms} ms";
    /// The switch of strong noise suppression in the voice panel.
    VoicePanelNoise = "Enhanced Noise Suppression";
    /// "Leave call" (the button that leaves, outside the voice panel).
    VoiceLeave = "Leave call";
    /// The voice panel's button that leaves.
    VoicePanelLeave = "Disconnect";
    /// "Unknown user": a voice participant the member list lacks.
    VoiceUnknownMember = "Unknown user";
    /// A voice room is close to the server's limit: `{name}`, `{users}`,
    /// `{limit}`.
    VoiceRoomNearLimit =
        "{name} has {users} people in voice. Its limit is {limit}; you can change it in the admin panel.";
    /// A voice room is large and the server has no limit: `{name}`,
    /// `{users}`, `{measured}`.
    VoiceRoomNoLimit =
        "{name} has {users} people in voice. Rooms above {measured} were not tested on a small server.";
    /// A voice channel whose name is unknown.
    VoiceRoomUnnamed = "A voice room";
    /// A moderator's action or a status line the server refused.
    VoiceActionForbidden = "You don't have permission to do that.";
    /// A moderator's action or a status line that did not go through.
    VoiceActionFailed = "That did not work. Try again.";
}
