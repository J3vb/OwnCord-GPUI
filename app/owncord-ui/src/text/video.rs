//! Camera and video.

keys! {
    /// Why there is no camera.
    CameraNoCamera = "No camera is connected.";
    /// Why there is no camera.
    CameraDenied = "Your system keeps OwnCord from the camera. Allow it in the privacy settings.";
    /// Why there is no camera.
    CameraBusy = "Another app is using the camera.";
    /// Why there is no camera.
    CameraUnsupported = "Parts your system needs for the camera are not installed.";
    /// Why there is no camera, on Linux.
    CameraUnsupportedLinux = "Camera support is missing. Install gstreamer1.0-plugins-good (Ubuntu/Debian), gstreamer1-plugins-good (Fedora) or gst-plugins-base and gst-plugins-good (Arch), then restart OwnCord.";
    /// Why there is no camera.
    CameraStopped = "The camera was unplugged or stopped.";
    /// Why there is no camera.
    CameraFailed = "Couldn't open the camera. Check that it is plugged in, then try again.";
    /// Why there is no camera; the camera button without the right.
    CameraNotAllowed = "You don't have permission to use video here.";
    /// Why there is no camera.
    CameraNotSent = "Couldn't send your camera to the call. Turn it on again.";
    /// The camera picked during a call does not work.
    CameraKept = "Couldn't use that camera. Still using the previous one.";
    /// The preview until its first picture.
    CameraOpening = "Opening the camera\u{2026}";
    /// The channel shows as many videos as it takes.
    CameraLimit = "This channel has reached its video limit.";
    /// The server did not take the camera: a timeout runs.
    CameraTimedOut = "You're timed out and can't turn on your camera right now.";
    /// The server did not take the camera: the new-member wait runs.
    CameraNewMember = "New members can't turn on their camera yet.";
    /// The server did not take the camera.
    CameraRefused = "The server did not turn your camera on.";
    /// Camera section of Voice & video.
    CameraHeading = "Camera";
    /// The camera to use.
    CameraDevice = "Video device";
    /// In the box of the preview while it is closed.
    CameraOff = "Camera off";
    /// Opens the preview.
    CameraPreview = "Preview camera";
    /// Closes it.
    CameraStopPreview = "Stop preview";
    /// Row.
    CameraMirror = "Mirror my camera preview";
    /// Its note.
    CameraMirrorDesc = "Only your own view. Others see you as you are.";
    /// Row.
    CameraQuality = "Camera quality";
    /// A camera quality.
    CameraLow = "Low";
    /// What it is.
    CameraLowDesc = "Low is 360p";
    /// A camera quality.
    CameraMedium = "Medium";
    /// What it is.
    CameraMediumDesc = "Medium is 720p";
    /// A camera quality.
    CameraHigh = "High";
    /// What it is.
    CameraHighDesc = "High is 1080p";
    /// A camera quality.
    CameraSource = "Source";
    /// What it is.
    CameraSourceDesc = "Source is what the camera gives, up to 4K";
    /// Row.
    CameraAutoPlay = "Automatically play cameras";
    /// Its note.
    CameraAutoPlayDesc = "Off: each camera waits for a click";
    /// Row.
    VideoFormat = "Video format";
    /// Its note.
    VideoFormatDesc = "How your video is packed for the call. Automatic suits most PCs.";
    /// Row.
    GraphicsCard = "Graphics card for video";
    /// Its note.
    GraphicsCardDesc = "Restart OwnCord to apply";
    /// Its note: the picked card is not in this PC.
    GraphicsCardMissing = "The card you picked is not in this PC, so Auto is used.";
    /// Its note: the app did not start on the picked card.
    GraphicsCardFailed = "OwnCord did not start on the card you picked, so it is back on Auto.";
    /// The system chooses.
    GraphicsCardAuto = "Auto";
    /// A choice made by the app.
    SettingAutomatic = "Automatic";
    /// A video format.
    VideoFormatVp8 = "VP8";
    /// A video format.
    VideoFormatH264 = "H.264";
    /// A video format.
    VideoFormatVp9 = "VP9";
    /// Keybinds row.
    KeybindsToggleCamera = "Turn camera on / off";
    /// When it works.
    KeybindsInCallNote = "In a call.";
    /// Keybinds row.
    KeybindsFullScreen = "Full screen";
    /// When it works.
    KeybindsFullScreenNote = "For the video under the pointer or on the stage.";
    /// "LIVE": someone shares their screen.
    Live = "LIVE";
}
