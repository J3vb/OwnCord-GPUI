//! Sharing a screen or window. Most texts are the current client's
//! (J3vb/OwnCord `Client/src/i18n/voice.ts`, AGPL-3.0).

keys! {
    /// The share button.
    ShareButton = "Share your screen";
    /// The share button while a screen is shared.
    ShareButtonOn = "Screen share: quality, source, stop";
    /// The share button's short name.
    CallScreen = "Share";
    /// The same while a screen is shared.
    CallScreenStop = "Stop";
    /// The picker's title.
    ShareTitle = "Choose what to share";
    /// Who will see it.
    ShareTo = "to {channel} \u{b7} {count} in the room";
    /// A tab of the picker.
    ShareScreens = "Screens ({count})";
    /// A tab of the picker.
    ShareWindows = "Applications ({count})";
    /// A whole screen, counted from 1.
    ShareScreen = "Screen {number}";
    /// Until the list is there.
    ShareLooking = "Looking for screens and windows…";
    /// In place of the list, when the picker of Windows comes next.
    ShareWindowsAsks = "Your desktop will now ask which screen or window to share. People in the call can then watch it. OwnCord only sets the quality below.";
    /// An empty tab.
    ShareNone = "Nothing to share in this tab.";
    /// In place of the large picture.
    ShareNoPicture = "No preview";
    /// A way to share.
    ShareCrisp = "Crisp Text";
    /// What it is for.
    ShareCrispFor = "for text and apps";
    /// A way to share.
    ShareSmooth = "Smooth Motion";
    /// What it is for.
    ShareSmoothFor = "for games and video";
    /// A quality.
    ShareLow = "Low";
    /// A quality.
    ShareMedium = "Medium";
    /// A quality.
    ShareHigh = "High";
    /// A quality.
    ShareSource = "Source";
    /// What a quality is.
    Share720 = "720p";
    /// What a quality is.
    Share720Slow = "720p \u{b7} 5 fps";
    /// What a quality is.
    Share1080 = "1080p";
    /// What a quality is.
    ShareNative = "Native";
    /// Pictures a second.
    ShareFps = "{fps} fps";
    /// Where the first choices come from.
    ShareDefaults = "Defaults from Settings \u{2192} Voice & video; applies to this share only.";
    /// Starts it.
    ShareGoLive = "Go Live";
    /// Shares the picked source in place of the one before.
    ShareSwitch = "Share this";
    /// The card's title.
    ShareCardWindow = "You're sharing a window";
    /// The card's title.
    ShareCardScreen = "You're sharing your screen";
    /// The card's title when only the desktop knows what the user picked.
    ShareCardAny = "You're sharing";
    /// On the user's own picture.
    ShareWhatOthersSee = "What others see";
    /// On it until the first picture, and on the card until others get one.
    ShareStarting = "Starting…";
    /// On it while the shared window shows nothing: it is minimised.
    ShareOpenWindow = "Open the window to start";
    /// Hides that picture.
    ShareHidePreview = "Hide preview";
    /// Brings it back.
    ShareShowPreview = "Show preview";
    /// The sound goes along.
    ShareSoundOn = "Audio on";
    /// It will in a moment.
    ShareSoundStarting = "Audio starting…";
    /// It does not.
    ShareSoundOff = "Audio off";
    /// On the card: what goes out.
    ShareSending = "Sending {height}p, {fps} fps, {rate}";
    /// The same before why it is not more.
    ShareSendingLess = "Sending {height}p, {fps} fps, {rate}.";
    /// Why it is not more.
    ShareLimitUpload = "Limited by bandwidth";
    /// Why it is not more.
    ShareLimitComputer = "Limited by CPU";
    /// Why it is not more.
    ShareLimitServer = "Limited by server to {rate}";
    /// In place of what goes out: it rests.
    ShareUnwatched = "Nobody is watching";
    /// Over the user's own shared screen in the call: its last line, in parts
    /// with a dot between them.
    OwnShareCapture = "Capture {fps} fps";
    /// Another part: what holds the share back.
    OwnShareNotLimited = "Not limited";
    /// The same.
    OwnShareCpu = "Limited by CPU";
    /// The same.
    OwnShareBandwidth = "Limited by bandwidth";
    /// The same.
    OwnShareOther = "Limited by something else";
    /// The same.
    OwnShareServer = "Limited by server to {value} Mbps";
    /// A size that goes out only when somebody watches it.
    OwnSharePaused = "{height}p paused";
    /// Switch on the card, where only the sound of everything can go along.
    ShareAllSound = "Share audio";
    /// Under that switch, where the system asks what to share.
    ShareAllSoundHint = "All sound playing on this computer, except OwnCord's own. People watching your share will hear it.";
    /// Under that switch, where OwnCord lists what can be shared.
    ShareListedSoundHint = "A screen shares all sound except OwnCord's own. One window shares only its app's sound. People watching hear it.";
    /// Above the ways to share.
    ShareModeHeading = "Stream mode";
    /// Above the qualities.
    ShareQualityHeading = "Quality";
    /// Picks another source.
    ShareChange = "Change source";
    /// Ends it.
    ShareStop = "Stop sharing";
    /// Why no screen is shared.
    ShareUnsupported = "Your system can't share a screen from OwnCord.";
    /// Why no screen is shared, on Linux.
    ShareNoPipeWirePart = "Screen sharing needs one more package. Install gstreamer1.0-pipewire (Ubuntu/Debian), pipewire-gstreamer (Fedora) or gst-plugin-pipewire (Arch), then restart OwnCord.";
    /// Why no screen is shared.
    ShareGone = "What you shared was closed.";
    /// Why no screen is shared.
    ShareFailed = "Failed to start screen sharing";
    /// The source picked in place of another does not work.
    ShareKept = "Couldn't change what you're sharing";
    /// Why no screen is shared any more.
    ShareStopped = "Your screen share stopped.";
    /// It did not come back with a call that was lost.
    ShareLost = "Your screen share stopped when the connection dropped";
    /// Under that: opens the picker.
    ShareAgain = "Share again";
    /// Why no screen is shared.
    ShareNotAllowed = "You don't have permission to share your screen here";
    /// Why no screen is shared.
    ShareNotSent = "Couldn't send your screen to the call. Share it again.";
    /// The server did not take the share: a timeout runs.
    ShareTimedOut = "You're timed out";
    /// The server did not take the share: the new-member wait runs.
    ShareNewMember = "New members wait a few minutes before they can do this.";
    /// The server did not take the share.
    ShareRefused = "The server did not start your screen share.";
    /// The picture goes on without its sound.
    ShareSoundFailed = "Couldn't share this app's sound. The picture is still shared.";
    /// Settings section.
    ShareHeading = "Screen share";
    /// Its row.
    ShareSetMode = "Stream mode";
    /// Its note.
    ShareSetModeDesc = "Choose whether screen shares prioritize razor-sharp text & desktop UI or smooth high-frame-rate motion for games and video.";
    /// Its row.
    ShareSetQuality = "Stream quality";
    /// Its note.
    ShareSetQualityDesc = "Medium stays smooth on slower connections; High sends sharper text and video. Changes take effect on your next screen share.";
    /// Its row.
    ShareSetFps = "Frame rate";
    /// Its note.
    ShareSetFpsDesc = "Higher frame rates use more bandwidth and depend on what the capture source and display can deliver. Takes effect the next time you start sharing.";
    /// A choice in it.
    ShareFps15 = "15 FPS";
    /// A choice in it.
    ShareFps30 = "30 FPS";
    /// A choice in it.
    ShareFps60 = "60 FPS";
    /// Its row.
    ShareSetCursor = "Capture mouse cursor";
    /// Its note.
    ShareSetCursorDesc = "Show the mouse pointer in shared windows and screens. Updates live on Windows desktop captures and on next share start elsewhere.";
    /// Its row.
    ShareSetCopy = "Send a backup copy for slow connections";
    /// Its note.
    ShareSetCopyDesc = "At Medium and High (up to 60 FPS), also send a lighter lower layer, so viewers on a weak connection get a softer picture instead of stutters. Takes effect when you next start sharing or change its quality.";
    /// Its row, on Windows.
    ShareSetWindowsPicker = "Use the Windows share picker";
    /// Its note.
    ShareSetWindowsPickerDesc = "Let Windows ask what to share, in a second window after OwnCord's quality step, instead of picking from OwnCord's own list. Turn it on if sharing from OwnCord's list doesn't work on this computer.";
    /// Its row.
    ShareSetRemember = "Remember muted streams";
    /// Its note.
    ShareSetRememberDesc = "Keep a stream muted the next time that person shares";
}
