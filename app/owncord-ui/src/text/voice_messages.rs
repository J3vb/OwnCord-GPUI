//! Voice messages (UI-102).

keys! {
    /// The play button.
    VoiceMessagePlay = "Play voice message";
    /// The play button while it plays.
    VoiceMessagePause = "Pause voice message";
    /// The play button while the file loads.
    VoiceMessageLoading = "Loading voice message";
    /// The speed button.
    VoiceMessageSpeed = "Playback speed";
    /// The file did not load or play.
    VoiceMessageFailed = "Couldn't play this voice message. Try again.";
    /// The microphone button of the message box.
    VoiceRecord = "Record voice message";
    /// The trash button of the recording bar.
    VoiceRecordDiscard = "Discard voice message";
    /// The send button of the recording bar.
    VoiceRecordSend = "Send voice message";
    /// The microphone gives nothing at all.
    VoiceRecordSilent = "Nothing is heard: check that the microphone is on and that this app may use it";
    /// It stopped by itself.
    VoiceRecordFull = "Reached the 5 minute limit: send it or discard it.";
    /// There is no microphone.
    VoiceRecordNoMicrophone = "No microphone was found.";
    /// The system keeps the microphone away from the app.
    VoiceRecordRefused = "OwnCord may not use the microphone. Allow it in your system settings and try again.";
    /// The microphone did not open.
    VoiceRecordNotStarted = "Couldn't start recording. Try again.";
    /// The microphone went away.
    VoiceRecordLost = "The microphone was disconnected, so the recording was discarded.";
    /// The sound could not be stored.
    VoiceRecordBroken = "Couldn't keep the recording. Record it again.";
    /// Under a second.
    VoiceRecordTooShort = "That recording was too short to send.";
    /// Over the server's limit.
    VoiceRecordTooLarge = "This voice message is too long for this server's upload limit.";
    /// The server blocks the file type.
    VoiceRecordTypeRefused = "This server doesn't accept voice messages in this format (.{ext}).";
    /// It could not be handed over.
    VoiceRecordNotSent = "Couldn't send the voice message. Try again.";
}
