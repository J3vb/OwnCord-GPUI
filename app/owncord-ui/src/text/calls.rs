//! Direct calls and the call view.

keys! {
    /// "Accept" on a call that rings.
    CallAccept = "Accept";
    /// "Decline" on a call that rings.
    CallDecline = "Decline";
    /// On the card of a call that rings: picks up with the camera on.
    CallJoinWithVideo = "Join with video";
    /// Over the card of a call that rings.
    CallCardDirect = "Incoming call · Direct";
    /// The same in a group.
    CallCardGroup = "Incoming call · Group";
    /// Who calls, on that card.
    CallCardCalls = "{name} is calling";
    /// Under it.
    CallCardIncoming = "Incoming call";
    /// The last message of the conversation, on that card.
    CallCardLast = "Last message: {text}";
    /// The keys that answer, on that card.
    CallCardAcceptKey = "Ctrl+Enter";
    /// What that key does.
    CallCardAcceptWord = "accept";
    /// The other key.
    CallCardDeclineKey = "Esc";
    /// What that key does.
    CallCardDeclineWord = "decline";
    /// A call is picked up while its server is away.
    CallNoAnswerNow = "Can't answer while reconnecting";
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
    /// "{name} didn't answer".
    CallNoAnswer = "{name} didn't answer";
    /// "No answer".
    CallNoAnswerShort = "No answer";
    /// "{name} is offline".
    CallPeerOffline = "{name} is offline";
    /// The user's own ring never went out.
    CallNotRung = "Your call did not go out";
    /// "You're still in the call, so {name} can join later".
    CallStillIn = "You're still in the call, so {name} can join later.";
    /// "Ring again".
    CallRingAgain = "Ring again";
    /// "Not in call".
    CallNotIn = "Not in call";
    /// "{name} left the call".
    CallPeerLeft = "{name} left the call";
    /// "{name} is calling…".
    CallIsCalling = "{name} is calling…";
    /// "Voice call".
    CallVoiceCall = "Voice call";
    /// "{people} · {time}": the call above the messages of a phone.
    CallBarDetail = "{people} · {time}";
    /// Who is in it: the user alone.
    CallBarPerson = "1 person";
    /// Who is in it: more.
    CallBarPeople = "{count} people";
    /// "Accept call".
    CallAcceptLong = "Accept call";
    /// "Decline call".
    CallDeclineLong = "Decline call";
    /// "{name} is in a call".
    CallLiveOne = "{name} is in a call";
    /// "{count} people are in a call".
    CallLiveMany = "{count} people are in a call";
    /// Over what joining that call does.
    CallInProgress = "Call in progress";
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
    /// "Leave call".
    CallLeave = "Leave call";
    /// "Collapse".
    CallFold = "Collapse";
    /// "Expand".
    CallUnfold = "Expand";
    /// "You".
    CallYou = "You";
    /// Your own camera: "alice (You)".
    CallTileYou = "{name} (You)";
    /// A shared screen: "alice (Screen)".
    CallTileScreen = "{name} (Screen)";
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
    CallStageHint = "Watch a stream or show your camera to use Stage";
    /// The edge between the call and its chat.
    CallChatResize = "Resize call chat";
    /// "Chat": the chat beside the call.
    CallChat = "Chat";
    /// "View": the call view's menu.
    CallView = "View";
    /// A View menu entry.
    CallViewPeople = "Show non-video participants";
    /// A View menu entry.
    CallViewSelf = "Show my camera";
    /// A View menu entry.
    CallViewStrip = "Show participant strip";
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
    CallCameraStarting = "Turning on your camera…";
    /// The arrow on the camera button.
    CallCameraPick = "Choose camera";
    /// "Flip" under the button from a phone's front camera to its back one.
    CallCameraFlip = "Flip";
    /// What that button does.
    CallCameraFlipHint = "Flip camera";
    /// The first entry of the camera list.
    CallCameraDefault = "Default";
    /// A camera that gives no name.
    CallCameraNumber = "Camera {n}";
    /// The camera list without a camera.
    CallCameraNone = "No camera found";
    /// "People" under its button.
    CallPeople = "People";
    /// Closes the strip with the people without video.
    CallPeopleHide = "Hide people";
    /// Opens it.
    CallPeopleShow = "Show people";
    /// The call view goes and the channel's chat has the whole pane.
    CallShowChat = "Show chat";
    /// Hides the chat beside the call.
    CallChatHide = "Hide chat";
    /// "Leave" under its button.
    CallLeaveShort = "Leave";
    /// The call, while its channel or conversation has no name here.
    CallUnnamed = "Voice Channel";
    /// Why the display stays on, where the system shows that.
    CallShowsPictures = "Video in a call";
    /// A video that is not watched.
    CallWatch = "Watch stream";
    /// Stops a stream.
    CallStopWatching = "Stop watching";
    /// Takes the tile off the stage.
    CallBackToGrid = "Back to grid";
    /// Opens the menu of somebody's tile.
    CallTileMore = "More options for {name}";
    /// On a camera's tile.
    CallCam = "CAM";
    /// Pins a tile.
    CallPin = "Pin";
    /// Unpins a tile.
    CallUnpin = "Unpin";
    /// A tile over the whole screen.
    CallMenuFullScreen = "Full screen";
    /// Back from it.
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
    /// Shows a tile in a window of its own.
    CallPopOut = "Pop out";
    /// In place of a tile that is in a window of its own.
    CallPoppedOut = "Playing in a pop-out window";
    /// It stays where it was.
    PopOutFailed = "Couldn't open the pop-out window";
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
    CallWindowTitle = "{name} — OwnCord";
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
