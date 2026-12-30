//! Direct calls and the call view.

keys! {
    /// "Accept" on a call that rings.
    CallAccept = "Accept";
    /// "Decline" on a call that rings.
    CallDecline = "Decline";
    /// `seconds`: how long it still rings.
    CallIsCallingYou = "is calling you · {seconds} s";
    /// In a group; `name` calls, `seconds` as above.
    CallGroupIsCalling = "{name} is calling · {seconds} s";
    /// "Calling {name}…".
    CallCalling = "Calling {name}…";
    /// Under the room of a call while another server is on screen.
    EndedCallServer = "on {server}";
    /// "Calling…".
    CallCallingShort = "Calling…";
    /// "Ringing stops after 30 seconds".
    CallRingingHint = "Ringing stops after 30 seconds.";
    /// "{name} declined the call".
    CallDeclined = "{name} declined the call";
    /// "{name} declined".
    CallDeclinedShort = "{name} declined";
    /// "Declined", where the name stands beside it.
    CallDeclinedWord = "Declined";
    /// "{name} didn't answer".
    CallNoAnswer = "{name} didn't answer";
    /// "No answer".
    CallNoAnswerShort = "No answer";
    /// "{name} is offline".
    CallPeerOffline = "{name} is offline";
    /// "Offline", as above.
    CallOfflineWord = "Offline";
    /// The user's own ring never went out.
    CallNotRung = "Your call did not go out";
    /// The same in a word.
    CallNotRungWord = "Not sent";
    /// "You're still in the call, so {name} can join later".
    CallStillIn = "You're still in the call, so {name} can join later.";
    /// "Ring again".
    CallRingAgain = "Ring again";
    /// "Not in call".
    CallNotIn = "Not in call";
    /// "{name} left the call".
    CallPeerLeft = "{name} left the call";
    /// "Left", where the name stands beside it.
    CallPeerLeftWord = "Left";
    /// "{name} is calling…".
    CallIsCalling = "{name} is calling…";
    /// "Voice call".
    CallVoiceCall = "Voice call";
    /// "Accept call".
    CallAcceptLong = "Accept call";
    /// "Decline call".
    CallDeclineLong = "Decline call";
    /// "{name} is in a call".
    CallLiveOne = "{name} is in a call";
    /// "{count} people are in a call".
    CallLiveMany = "{count} people are in a call";
    /// "Join to talk".
    CallJoinHint = "Join to talk.";
    /// "Joining leaves {channel}".
    CallSwitchHint = "Joining leaves {channel}.";
    /// "Join call".
    CallJoin = "Join call";
    /// "Switch to this call".
    CallSwitch = "Switch to this call";
    /// "{name} is speaking".
    CallSpeaking = "{name} is speaking";
    /// "Speaking", under the time of a call.
    CallSpeakingWord = "Speaking";
    /// "Leave call".
    CallLeave = "Leave call";
    /// "Collapse".
    CallFold = "Collapse";
    /// "Expand".
    CallUnfold = "Expand";
    /// "You".
    CallYou = "You";
    /// "Resize call".
    CallResize = "Resize call";
    /// The button that calls a DM.
    CallStart = "Call";
    /// The tooltip of the Call button in a direct message's header.
    CallStartInDm = "Start a call";
    /// The tooltip of the video call button in a direct message's header.
    CallStartVideo = "Start a video call";
    /// That button while the user is in the call.
    CallRunning = "In this call";
    /// "Stage": one video large, the others small below it (UI-68).
    CallStage = "Stage";
    /// "Grid".
    CallGrid = "Grid";
    /// Why Stage cannot be used.
    CallStageHint = "Watch a stream or show your camera to use Stage.";
    /// The edge between the call and its chat.
    CallChatResize = "Drag to resize the chat";
    /// "Chat": the chat beside the call.
    CallChat = "Chat";
    /// "View": the call view's menu.
    CallView = "View";
    /// A View menu entry.
    CallViewPeople = "Show people without video";
    /// A View menu entry.
    CallViewSelf = "Show my camera";
    /// A View menu entry.
    CallViewStrip = "Show the people strip";
    /// Who shares a screen.
    CallSharingOne = "{name} is sharing their screen";
    /// Who shares a screen.
    CallSharingMe = "You are sharing your screen";
    /// Who shares a screen.
    CallSharingMore = "{name} and {count} more are sharing";
    /// "Camera" under its button.
    CallCamera = "Camera";
    /// The camera button while it is on.
    CallCameraOff = "Turn off camera";
    /// "Turn on camera".
    CallCameraOn = "Turn on camera (the call can see you)";
    /// The button of the preview that turns the camera on.
    CallCameraConfirm = "Turn on camera";
    /// The user's own tile until its first picture.
    CallCameraStarting = "Turning on your camera\u{2026}";
    /// The arrow on the camera button.
    CallCameraPick = "Choose a camera";
    /// The first entry of the camera list.
    CallCameraDefault = "Default camera";
    /// The camera list without a camera.
    CallCameraNone = "No camera found";
    /// "People" under its button.
    CallPeople = "People";
    /// "Leave" under its button.
    CallLeaveShort = "Leave";
    /// The call, while its channel or conversation has no name here.
    CallUnnamed = "Voice channel";
    /// Why the display stays on, where the system shows that.
    CallShowsPictures = "Video in a call";
    /// The call bar's middle: channel and people.
    CallLine = "{channel} \u{00b7} {count} in call";
    /// A shared screen that is not watched.
    CallWatch = "Watch stream";
    /// A camera that does not play.
    CallShowCamera = "Show camera";
    /// Stops a stream.
    CallStopWatching = "Stop watching";
    /// Stops somebody's camera.
    CallStopCamera = "Hide camera";
    /// Pins a tile.
    CallPin = "Pin";
    /// Unpins a tile.
    CallUnpin = "Unpin";
    /// A tile over the whole screen.
    CallFullScreen = "Full screen (F)";
    /// Back from it.
    CallExitFullScreen = "Exit full screen (F)";
    /// A tile menu entry.
    CallMenuFullScreen = "Full screen";
    /// Back from it: a tile menu entry and a button.
    CallMenuExitFullScreen = "Exit full screen";
    /// A tile menu entry.
    CallToStage = "Put on stage";
    /// A tile menu entry.
    CallOffStage = "Take off stage";
    /// A tile's size.
    CallSmall = "Small";
    /// A tile's size.
    CallMedium = "Medium";
    /// A tile's size.
    CallLarge = "Large";
    /// Opens the direct message with somebody.
    CallMessage = "Message";
    /// Hides the user's own tile.
    CallHideSelf = "Hide my camera";
    /// A video without the call's encryption.
    CallRefused = "This video is not encrypted, so OwnCord does not show it.";
    /// The call view of a call with nobody else.
    CallAlone = "You are the only one here";
    /// Shows a tile in a window of its own.
    CallPopOut = "Pop out";
    /// In place of a tile that is in a window of its own.
    CallPoppedOut = "Playing in a pop-out window";
    /// Brings that tile back.
    CallBringBack = "Bring back";
    /// Shows the whole call in a window of its own.
    CallPopOutAll = "Pop out call";
    /// Brings the whole call back.
    CallBringBackAll = "Bring the call back";
    /// Keeps a pop-out window over the others.
    CallKeepAbove = "Keep on top";
    /// No longer keeps it there.
    CallKeepAboveOff = "No longer keep on top";
    /// Closes a pop-out window.
    CallCloseWindow = "Close";
    /// The title of a pop-out window, for the taskbar.
    CallWindowTitle = "{name} \u{2014} OwnCord";
    /// A call from a group that a newer call replaced: `{name}`.
    CallMissedGroup = "Missed call in {name}";
    /// What `{text}` says of a call, and the server it is on: `{server}`.
    CallOnServer = "{text} \u{b7} {server}";
    /// A call before the other person accepted the message request:
    /// `{name}`.
    CallNeedsAcceptance = "Calls work once {name} accepts your message request";
    /// "{name} started a call".
    CallRowLive = "{name} started a call";
    /// "Join": the button on a running call's row.
    CallRowJoin = "Join";
    /// "{name} started a call that lasted a few seconds".
    CallRowSeconds = "{name} started a call that lasted a few seconds";
    /// "{name} started a call that lasted 1 minute".
    CallRowMinute = "{name} started a call that lasted 1 minute";
    /// "{name} started a call that lasted {count} minutes".
    CallRowMinutes = "{name} started a call that lasted {count} minutes";
    /// "You missed a call from {name} that lasted a few seconds".
    CallRowMissedSeconds = "You missed a call from {name} that lasted a few seconds";
    /// "You missed a call from {name} that lasted 1 minute".
    CallRowMissedMinute = "You missed a call from {name} that lasted 1 minute";
    /// "You missed a call from {name} that lasted {count} minutes".
    CallRowMissedMinutes = "You missed a call from {name} that lasted {count} minutes";
}
