# Video (D-280, D-281)

- `VideoViews` and `VideoStage` (`owncord-voice-api/src/video/`) are the two
  ends of one shared state behind a short lock: open views with their size
  and next picture, the feed of each source, refused sources. Sources are
  keyed by session, since user ids are per server.
- The engine task waits on `VideoStage::changed` next to its other inputs.
  `engine/video.rs` compares what the views want with what the room was
  asked for: more goes out at once, less after 500 ms. A new room starts
  from nothing, so after a rejoin everything still wanted is asked for again.
- `MediaRoom::receive_video` takes the whole wish. In the LiveKit room the
  engine's call and the event forwarder (new publications, tracks that
  arrive) apply it under one lock, so the last one applied is the latest.
  A source has one publication: the newest of a sender that has more (see
  "Engine").
  Subscribing is the first step; the size and the pause go out once the
  track arrives, both in one message (`update_video_dimensions` after
  switching the track on or off). `set_enabled` is not used: it sends its own
  message from a task of its own, which can overtake the size. The same can
  happen to two sizes, so 300 ms after the last change every track's settings
  are sent once more (G-641).
- A source that arrived once stays subscribed until its publication ends:
  closing its last view only pauses it. A track that was unsubscribed and
  asked for anew may not be reported again (G-643).
- A track that arrives is shown only when its publication is encrypted with
  the call's scheme and the SDK has a cryptor for it, as for microphones.
- One reader task per track moves decoded frames from the SDK's queue (one
  frame) into the track's newest-frame slot; the `oc-video` thread, started
  with the first track, makes the pictures and parks when no view is ready.
  The engine's close stops and joins it.
- The first frame that is too large to draw ends its track. That source is
  not asked for again in this room (`too_large` in `room/video.rs`).
- A paused track drops its frames: the SDK turns what still comes from a
  switched-off track black (G-642). One its sender switched off (muted)
  makes its views wait.
- A track that ends takes its pictures with it at once
  (`VideoFeed::end`), also the one being made.

- With the server's `voice_video_fec_enabled` every track that arrives asks for
  repair data (`room/receive_video.rs`, D-680), so that a lost packet does not
  need a new picture. The switch counts for tracks that are there already.

## This user's camera (D-282, D-283, D-717)

- **Capture.** `owncord-platform::camera` lists and opens cameras (GStreamer
  on Linux, Media Foundation on Windows, AVFoundation on the iPhone) and hands
  out borrowed I420 or NV12 pictures. `camera.rs` runs one thread per capture
  (`Capture`): it scales a picture to the chosen quality when it is larger,
  takes the full range of a JPEG camera to that of video (G-862), and gives it
  to the publication, the user's own tile and the preview. The first picture may
  take 10 s; after it, 2 s without one are logged. The diagnostics have a line
  when a camera that is on sends no pictures any more, and one when it does
  again (`engine/camera_flow.rs`). A new capture first waits
  for the threads of those before it, since most cameras open once, but 3 s at
  most: a driver that hangs holds up no other camera. The capture runs on
  while the window is hidden.
- **Another camera during a call** opens beside the one that is sent, and
  takes over with its first picture (`LocalCamera::switch`, after the current
  client's `cameraDeviceSwitch.ts`). One that gives none changes nothing. One
  that is refused is opened once more alone, as it may be the same camera
  under another name, and the first one comes back when that fails. In both
  cases `VoiceError::CameraKept` tells it: the client puts the setting back
  and the user reads it. Another quality of the same camera, and a choice in
  the preview without a call, close the camera first.
- **On a phone** (D-717) one camera runs at a time, so a switch always takes
  that second way: the first goes off, the other opens alone. The system asks the
  user once whether the app may use the camera. The capture waits for the answer
  (`CaptureState::Asking`, 60 s), and only then the 10 s for a first picture
  start. A picture is turned upright before it goes on, so its sides swap when
  the app turns with the phone. The publication takes that as it is
  (`VideoSpec::fits`), and the others keep the picture.
- **Reading a code** (D-718) is a capture of its own (`engine/task/camera/`):
  the back camera of the phone. It works without a call, and it never takes the
  camera from one: the scanner then says that it could not start.
- **One place decides.** `EngineTask::camera` (`engine/task/camera.rs`) runs
  after every step of the engine and compares what is wanted (on, a preview
  open, the settings, the right to send it) with what is there (the capture,
  the publication). Nothing else starts or stops them, so an order that comes
  in the middle of a publish, a rejoin or a device switch needs no case of
  its own. What comes of a publish that was given up is withdrawn.
- **Sending.** `room/video_track.rs` builds the options: up to three sizes (VP9
  as one stream with layers), none for the Source quality, the rate under
  the server's limit (`VoiceDirective::SetVideoRules`). `dynacast` pauses sizes
  nobody watches. As for the microphone, nothing is published before the
  call is secured, and the send slot is set again on the new track.
- **Format.** `engine/video_format.rs` sends the chosen format while everyone in
  the call announced it, else VP8. It goes down 1.5 s after somebody who
  cannot show it joins, and up again once that has been stable for 10 s and
  30 s after the last change, so that people coming and going do not cause a
  row of republishes. Left to the engine, the format is H.264 where the
  graphics card makes it on Windows, else VP8.
- **The end of it.** A camera that fails goes off with a `CameraProblem` and
  is not opened again until the user asks. When the server takes the right
  away, the camera and its light go off. A media connection that comes back
  brings the camera with it.
- **The server's side** (`owncord-client/src/voice.rs`). `voice_camera` goes
  out once the engine sends pictures and once it stopped, so the server never
  lists a camera that is not there; at most two a second, the last one always.
  A refusal turns the camera off (`VoiceNotice::CameraRefused`), except over
  the rate limit, where it is sent again. A refusal carries the id of its
  frame, so a late one about an older frame changes nothing. The camera is
  back in a call joined again after the connection was lost, on in one the user
  joins with video (`VoiceOrchestrator::camera_in`, D-642), and off in every other new call,
  also one a moderator moved the user to.

## The call view and its windows (UI-68 to UI-74, D-285)

- `feat-voice-ui` draws the call; the server shell gives it two places
  (`CallUi`: the main pane and the spot above the voice panel) and does not
  know the crate. `CallGrid` (`owncord-viewmodel`) holds what is shown: who
  shows what, sizes, pins, the stage, what is stopped, watched or popped out,
  and the View menu's choices. `tile_pack.rs` lays the tiles out.
- The panel of a direct call has the tiles in it (UI-63, D-640):
  `ViewModels::dm_tiles` says which panel, `CallUi::tiles` draws them there, and
  `CallGrid` then holds the people who are rung or missing too.
- `CallView` keeps one `Surface` per video that plays. A surface asks for
  pictures in the size it is drawn at and stops when it is not drawn for a
  second, whatever covers it, so nothing is received and no camera stays on
  for a picture nobody sees.
- The display stays on while a surface of the call shows a picture in a
  visible window (`surface/awake.rs`, `platform::DisplayOn`): a still shared
  screen counts too, the look at the own camera does not.
- The user's own shared screen draws no picture that equals the last one, and
  at most five a second while the window is on that same screen (G-868).
- The camera goes on through a preview only (UI-72): `CameraPreview` opens
  above the button that was pressed, in the window of that button. The
  settings page has the same picture without the call (`CameraCheck`), which
  goes with the page. Mirroring is a property of the view, never of what is
  sent.
- Flip, beside the camera button, is there while the camera is on and the
  computer or phone says that it has both a front and a back camera. It picks the
  first camera of the other side, as the list of cameras would.
- An app that leaves the front of the phone loses the camera to the system.
  `CameraAway` (`background.rs`) turns it off for the others too, also one that
  goes on only then, and on again when the app is back in the same call.
- `popout.rs` keeps the windows in step with `CallGrid`. A window the user
  closes is brought back in the grid; the call's own window holds a second
  `CallView`, and the main pane shows where the call went.
- `voice.graphics_card` picks the card all windows are drawn with (D-284).
