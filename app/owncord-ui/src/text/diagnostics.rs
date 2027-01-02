//! Connection test, help and logs.

keys! {
    /// The connection test's heading.
    DiagTitle = "Connection test";
    /// What the test does.
    DiagIntro = "Checks this client's connection. To check incoming voice or video, join a call with someone speaking or sharing video before starting. The test does not join a call or send microphone audio.";
    /// Before the first test.
    DiagReady = "Ready to test.";
    /// The tick box for the microphone step.
    DiagMicrophone = "Include a brief microphone permission check";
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
    DiagUnfinished = "The test could not finish. Try again.";
    /// The server changed while it ran.
    DiagServerChanged = "The signed-in session changed. Run a new test for the current server.";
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
    DiagStepLine = "{step}: {status}";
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
    DiagLimitsText = "Results describe this device and this moment. Incoming media checks do not verify speaker output, outgoing delivery or anyone's encryption identity. Other networks may behave differently.";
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
    DiagServerRefused = "The server could not be reached through the normal certificate-checked connection. Check the server address and any certificate prompt, then retry.";
    /// The sign-in works.
    DiagSignInAccepted = "The server accepted a fresh request for your signed-in account.";
    /// It does not.
    DiagSignInRefused = "The account request failed. Reconnect or sign in again, then retry.";
    /// Nobody is signed in.
    DiagSignInFirst = "Sign in to test access to your account.";
    /// The live connection answered.
    DiagMessagesAnswered = "A fresh heartbeat response arrived on your authenticated message connection.";
    /// It did not.
    DiagMessagesSilent = "No live heartbeat response arrived. Wait for reconnection or check whether your network allows WebSocket connections.";
    /// The microphone works.
    DiagMicrophoneHeard = "Your microphone opened and reported audio. The test capture has stopped; nothing was recorded or sent.";
    /// The default one works.
    DiagMicrophoneDefaultHeard = "Your saved microphone is not connected, so calls will use the system default. The default opened and reported audio; nothing was recorded or sent.";
    /// It sent nothing.
    DiagMicrophoneSilent = "The microphone opened but no audio arrived. Check that it is not muted at the system level, or pick another microphone in Voice & video settings.";
    /// There is no microphone.
    DiagMicrophoneMissing = "No input device was found. Plug one in and run the test again.";
    /// It did not open.
    DiagMicrophoneFailed = "The selected microphone could not open. Check Voice & video settings and reconnect your device.";
    /// It took too long.
    DiagMicrophoneTimeout = "The microphone did not open in time. Reconnect it, then retry.";
    /// A call uses it.
    DiagMicrophoneInCall = "You are in a call, so its capture already holds your microphone and it was not opened again. The level bar in Voice & video settings shows it live.";
    /// The user left it out.
    DiagMicrophoneSkipped = "Microphone check was not selected.";
    /// The call is connected.
    DiagVoiceConnected = "Your current call has an open voice signaling connection.";
    /// It is not.
    DiagVoiceDisconnected = "The current voice signaling connection is not open. Wait for voice recovery or leave and rejoin the channel.";
    /// The user is in no call.
    DiagVoiceNoCall = "Join a voice channel yourself, then run this test again.";
    /// Sound arrived, and no video.
    DiagMediaPassed = "Incoming {kinds} decoded during this check. This does not test your speakers, outgoing media, or the other person's identity.";
    /// Their sound.
    DiagKindAudio = "audio";
    /// Their picture.
    DiagKindVideo = "video";
    /// Both.
    DiagKindBoth = "audio and video";
    /// None arrived.
    DiagMediaQuiet = "No advancing decoded media was observed. Ask someone to speak or share video and retry. If they are already sending, check voice permissions, encryption warnings and the media network path.";
    /// The call changed meanwhile.
    DiagMediaCallChanged = "The call changed during the check. Run it again in your current call.";
    /// The user is in no call.
    DiagMediaNoCall = "Join a call with another person speaking or sharing video to test incoming media.";
    /// The call has to connect first.
    DiagMediaNoVoice = "Restore the voice connection before checking incoming media.";
    /// The heading over what to send when asking for help.
    HelpTitle = "Get help";
    /// Copies a report about the app.
    HelpCopy = "Copy diagnostics";
    /// Shows the log files.
    HelpFolder = "Open log folder";
    /// What the buttons do.
    HelpNote = "Nothing is sent anywhere. Save the report and share it yourself. Read it first: a log line can name your server.";
    /// It could not be shown.
    HelpFolderFailed = "Could not open the log folder. Use Export support bundle instead.";
    /// Saves the report in a file.
    HelpSave = "Export support bundle";
    /// The report is being made.
    HelpSaving = "Saving…";
    /// The report is on the disk.
    HelpSaved = "Support bundle saved.";
    /// It is not.
    HelpSaveFailed = "Export failed. Try another folder.";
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
    EventLogDesc = "Records what calls, devices and the server connection did, without names, messages or addresses. It stays on this device and goes into the support bundle. Turning it off deletes it.";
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
    LogsLevel = "Min level:";
    /// Copies the listed lines.
    LogsCopyAll = "Copy all";
    /// Empties the list.
    LogsClear = "Clear";
    /// The list is empty.
    LogsEmpty = "No log entries.";
    /// Unfolds the voice engine's state.
    LogsVoice = "Voice engine state";
    /// The heading over the test modes of a shared screen.
    ShareTesting = "Screen share testing";
    /// The test mode of a shared screen.
    ShareTestMode = "Test mode";
    /// Who it is for, and when it counts.
    ShareTestModeDesc = "For testing only. Takes effect the next time you share.";
    /// No test.
    ShareTestNormal = "Normal (default)";
    /// Text, and pictures are left out first.
    ShareTestSharpSize = "Sharp text, keep resolution";
    /// Text, and both give way.
    ShareTestSharpBoth = "Sharp text, smooth fallback";
    /// Text, and the picture gets smaller first.
    ShareTestSharpRate = "Sharp text, keep frame rate";
    /// Motion, and pictures are left out first.
    ShareTestSmoothSize = "Smooth motion, keep resolution";
    /// Motion, and both give way.
    ShareTestSmoothBoth = "Smooth motion, balanced";
    /// Motion, and the picture gets smaller first.
    ShareTestSmoothRate = "Smooth motion, keep frame rate";
}
