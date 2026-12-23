//! Streamer mode.

keys! {
    /// The setting.
    StreamerMode = "Streamer mode";
    /// What it does.
    StreamerModeDesc =
        "Hides server addresses, invite links, IP addresses, 2FA keys and recovery codes, and shows message notifications without the sender or the text.";
    /// Its state.
    StreamerIsOff = "Off now.";
    /// Its state.
    StreamerIsOn = "On now.";
    /// Its state, when the user did not switch it on.
    StreamerIsAuto =
        "On now, turned on automatically. It turns off again when the reason ends.";
    /// The heading over the reasons.
    StreamerAuto = "Turn on automatically";
    /// A reason.
    StreamerOnShare = "While I share my screen";
    /// When that counts.
    StreamerOnShareDesc =
        "On from the moment you share your screen in a call until the share ends.";
    /// A reason.
    StreamerOnObs = "While OBS is running";
    /// When that counts.
    StreamerOnObsDesc =
        "On while OBS Studio, Streamlabs or XSplit is open on this computer. OwnCord checks every 15 seconds and only looks at program names.";
    /// Keybinds: switches it.
    StreamerKey = "Toggle streamer mode";
    /// The key switched it on.
    StreamerToastOn = "Streamer mode on";
    /// The key switched it off.
    StreamerToastOff = "Streamer mode off";
    /// The key switched the user's own switch off, and a reason still holds.
    StreamerToastStays =
        "Streamer mode stays on while you share your screen or OBS is running";
}
