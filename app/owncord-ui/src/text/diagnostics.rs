//! Connection test, help and logs.

keys! {
    /// The connection test's heading.
    DiagTitle = "Connection test";
    /// What the test does.
    DiagIntro =
        "Checks this client's connection. To check incoming voice, join a call with someone speaking before you start. The test does not join a call or send microphone audio.";
    /// The tick box for the microphone step.
    DiagMicrophone = "Include a brief microphone check";
    /// Starts the test.
    DiagStart = "Start connection test";
    /// Starts it again.
    DiagAgain = "Run again";
    /// Stops it.
    DiagCancel = "Cancel test";
    /// It runs.
    DiagTesting = "Testing…";
    /// The user stopped it.
    DiagCancelled = "Test cancelled.";
    /// It ended before its last step.
    DiagUnfinished = "Couldn't finish the test. Try again.";
    /// The server changed while it ran.
    DiagServerChanged = "You changed to another server. Run a new test for this one.";
    /// No step failed.
    DiagAllWell = "Test complete. Everything tested is working.";
    /// One step failed.
    DiagProblemOne = "Test complete. 1 problem found.";
    /// Several steps failed.
    DiagProblems = "Test complete. {count} problems found.";
    /// No step could be tested.
    DiagNothing = "Test complete. Nothing could be tested yet.";
    /// How many steps passed.
    DiagCountPassed = "{count} passed";
    /// How many failed.
    DiagCountFailed = "{count} failed";
    /// How many had nothing to test.
    DiagCountNotTested = "{count} not tested";
    /// One step in words.
    DiagStepLine = "{step}: {status}. {detail}";
    /// A step works.
    DiagPassed = "Passed";
    /// A step runs.
    DiagRunning = "Running";
    /// A step does not work.
    DiagFailed = "Failed";
    /// A step had nothing to test.
    DiagNotTested = "Not tested";
    /// Unfolds the test's limits.
    DiagLimits = "What this test does not check";
    /// The test's limits.
    DiagLimitsText =
        "Results describe this PC and this moment. The incoming voice check does not verify your speakers, what others hear from you or anyone's encryption identity. Other networks may behave differently.";
    /// The first step.
    DiagStepServer = "Server";
    /// The second.
    DiagStepSignIn = "Sign-in";
    /// The third.
    DiagStepMessages = "Messages";
    /// The fourth.
    DiagStepMicrophone = "Microphone";
    /// The fifth.
    DiagStepVoice = "Voice";
    /// The sixth.
    DiagStepMedia = "Media";
    /// A step works on it.
    DiagChecking = "Checking…";
    /// The last step waits for sound and video.
    DiagListening =
        "Waiting a few seconds for sound and video from the call. Ask someone in it to speak.";
    /// The server answered.
    DiagServerReached =
        "This client reached the server through its normal certificate-checked connection.";
    /// No server is open.
    DiagNoServer = "Choose and connect to a server, then run this test again.";
    /// The server was too late.
    DiagServerTimeout =
        "The server did not respond in time. Check your connection and server address, then retry.";
    /// The server could not be reached.
    DiagServerRefused =
        "Couldn't reach the server through the normal certificate-checked connection. Check the server address and any certificate prompt, then run the test again.";
    /// The sign-in works.
    DiagSignInAccepted = "The server accepted a fresh request for your signed-in account.";
    /// It does not.
    DiagSignInRefused =
        "Couldn't ask the server for your account. Reconnect or sign in again, then run the test again.";
    /// Nobody is signed in.
    DiagSignInFirst = "Sign in, then run this test again.";
    /// The live connection answered.
    DiagMessagesAnswered = "A fresh reply arrived on your live message connection.";
    /// It did not.
    DiagMessagesSilent =
        "No reply arrived on the live message connection. Wait until it reconnects, or check whether your network allows WebSocket connections.";
    /// The microphone works.
    DiagMicrophoneHeard =
        "Your microphone opened and reported audio. Nothing was recorded or sent.";
    /// The default one works.
    DiagMicrophoneDefaultHeard =
        "Your saved microphone is not connected, so calls will use the system default. The default opened and reported audio. Nothing was recorded or sent.";
    /// It sent nothing.
    DiagMicrophoneSilent =
        "The microphone opened but no audio arrived. Check that it is not muted at the system level, or pick another microphone in Settings > Voice & video.";
    /// There is no microphone.
    DiagMicrophoneMissing = "No input device was found. Plug one in and run the test again.";
    /// It did not open.
    DiagMicrophoneFailed =
        "Couldn't open the microphone. Allow it in your system's privacy settings, check Settings > Voice & video and reconnect your device.";
    /// It took too long.
    DiagMicrophoneTimeout = "The microphone did not open in time. Reconnect it, then retry.";
    /// A call uses it.
    DiagMicrophoneInCall =
        "You are in a call that already uses your microphone, so it was not opened again.";
    /// The user left it out.
    DiagMicrophoneSkipped = "The microphone check was not selected.";
    /// The call is connected.
    DiagVoiceConnected = "Your current call is connected.";
    /// It is not.
    DiagVoiceDisconnected =
        "Your current call is not connected. Wait until it recovers, or leave and join the channel again.";
    /// The user is in no call.
    DiagVoiceNoCall = "Join a voice channel yourself, then run this test again.";
    /// Sound arrived, and no video.
    DiagMediaHeard =
        "Sound from the call arrived during this check, video did not. That is right while you watch no camera or screen. This does not test your speakers, what you send, or the other person's identity.";
    /// Video arrived, and no sound.
    DiagMediaSeen =
        "Video from the call arrived during this check, sound did not. Ask someone in it to speak and retry. If they already are, check voice permissions and your network.";
    /// Both arrived.
    DiagMediaHeardAndSeen =
        "Sound and video from the call arrived during this check. This does not test your speakers, what you send, or the other person's identity.";
    /// None arrived.
    DiagMediaQuiet =
        "No sound or video arrived from the call. Ask someone in it to speak and retry. If they already are, check voice permissions, encryption warnings and your network.";
    /// The call changed meanwhile.
    DiagMediaCallChanged = "The call changed during the check. Run it again in your current call.";
    /// The user is in no call.
    DiagMediaNoCall =
        "Join a call with another person speaking to test incoming sound and video.";
    /// The call has to connect first.
    DiagMediaNoVoice =
        "The voice connection has to work before incoming sound and video can be checked.";
    /// The heading over what to send when asking for help.
    HelpTitle = "Get help";
    /// Copies a report about the app.
    HelpCopy = "Copy diagnostics";
    /// Shows the log files.
    HelpFolder = "Open log folder";
    /// What the buttons do.
    HelpNote =
        "Nothing is sent anywhere. Save the report and share it yourself. Read it first: a log line can name your server.";
    /// It could not be shown.
    HelpFolderFailed = "Couldn't open the log folder. Use Save report instead.";
    /// Saves the report in a file.
    HelpSave = "Save report";
    /// The report is being made.
    HelpSaving = "Saving…";
    /// The report is on the disk.
    HelpSaved = "Report saved. Share it only with someone who helps you.";
    /// It is not.
    HelpSaveFailed = "Couldn't save the report. Try another folder.";
    /// The last run crashed.
    LastRunCrashed = "OwnCord closed unexpectedly";
    /// The last run was ended while its window hung.
    LastRunFroze = "OwnCord stopped responding";
    /// The system ended the last run to get memory back.
    LastRunMemory = "Your PC ran out of memory and closed OwnCord";
    /// When that was, and what the user can do.
    LastRunNotice =
        "{time}. A report can help find out why. It stays on your PC until you share it.";
    /// Closes the notice.
    LastRunDismiss = "Dismiss";
    /// The line in the settings.
    LastRunLine = "{what} · {time}";
    /// Something was copied.
    HelpCopied = "Copied!";
    /// The event log's switch.
    EventLogLabel = "Keep a diagnostic event log";
    /// What the event log holds.
    EventLogDesc =
        "Records what calls, devices and the server connection did, without names, messages or addresses. It stays on this PC and is part of Copy diagnostics. Turning it off deletes it.";
    /// The heading over the folded parts.
    LogsTechnical = "Technical details";
    /// Unfolds the log's lines.
    LogsClient = "Client logs";
    /// How many lines.
    LogsEntries = "{count} entries";
    /// One line.
    LogsEntriesOne = "1 entry";
    /// How many warnings.
    LogsWarnings = "{count} warnings";
    /// One warning.
    LogsWarningsOne = "1 warning";
    /// How many errors.
    LogsErrors = "{count} errors";
    /// One error.
    LogsErrorsOne = "1 error";
    /// Which lines are listed.
    LogsShow = "Show";
    /// Every line.
    LogsAll = "All";
    /// Details too.
    LogsDebug = "Debug";
    /// What happens.
    LogsInfo = "Info";
    /// Warnings.
    LogsWarn = "Warnings";
    /// Errors.
    LogsError = "Errors";
    /// The least serious level the log takes.
    LogsLevel = "Record from";
    /// Copies the listed lines.
    LogsCopyAll = "Copy all";
    /// Empties the list.
    LogsClear = "Clear";
    /// The list is empty.
    LogsEmpty = "No log entries.";
    /// Unfolds the voice engine's state.
    LogsVoice = "Voice engine state";
}
