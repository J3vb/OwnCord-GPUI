# Audio (D-57)

- `owncord_voice::audio::SystemAudio` is the `AudioIo` the app builds
  (`SystemAudio::new()`) and hands to `LiveKitEngine::start`. Nothing is
  opened before the first device list or call. One device thread
  (`oc-audio`) owns the cpal host (WASAPI on Windows; PulseAudio protocol,
  ALSA as the fallback, on Linux) and opens, switches and closes streams;
  the engine's calls write the wanted state and wake the thread (wakes
  are coalesced, at most one is queued) or touch wait-free state. The
  thread reads the wanted state on every turn: every 250 ms while a call
  runs or a stream is open, and on each wake. Between calls it sleeps
  until woken; a device list request is a flag it answers on its next
  turn. If the thread is found gone, the call gets `Device(Failed)` once for
  playout and once for capture.
  Formats: any PCM sample format the device offers, converted to f32 at
  the callback edge into a buffer allocated when the stream is built (the
  current client's `stream_format.rs` choice); playout at 48 kHz, capture
  at the device's own rate (48 kHz when offered).
- Capture: the input callback mixes the device's channels to mono and
  writes the samples, at the device's rate, to an `rtrb` ring of 100 ms;
  what does not fit is dropped and counted. A sender thread per capture
  stream (`oc-audio-send`, woken by the callback) takes the samples off the
  ring, converts them to exact 10 ms 48 kHz frames (a 48 kHz device passes
  straight through; any other rate goes through `rubato`'s FFT resampler,
  whose buffers are allocated when the stream opens), runs the
  `CaptureStage` hook and hands the frame to the attached `FrameSink`: the published track's `NativeAudioSource`
  (unbuffered, so `capture_frame` completes at once). The device callback
  never calls into libwebrtc.
- Processing (D-258, `audio/process.rs`, on the sender thread): one
  `Processor` per capture stream. Echo cancellation first gets what the
  output callback played since the last frame (a ring of its own; what
  played while no microphone ran is thrown away), and with it what clips
  and the app's own sounds played on their streams (`audio/beside.rs`),
  then the frame goes
  through the APM, RNNoise, the input volume (a ramp over one frame) and
  the gate. RNNoise runs only with the enhanced suppression on. While a gate
  runs, the speech models of `owncord-speech` judge every 32 ms of the sound
  from before RNNoise (D-710). The gate starts closed, opens on two verdicts
  in a row that hear a voice, and closes after 13 that do not; the voice runs
  10 frames behind it, or what the user set for the enhanced suppression
  (D-641), so the attack does not clip a word. After a pause 10 frames
  longer than that in an open gate it catches up and goes on without that
  delay, which comes back when the gate closes (`audio/lookahead.rs`); behind
  a buffer of about 290 ms or more the gate closes first. A closed gate sends
  digital silence. Automatic sensitivity places the threshold between the
  learned noise floor and the voice; the last value survives a device
  change, a mute and the next call. A manual sensitivity of 100 runs no
  gate. Changing a setting rebuilds only the part it moves.
- Microphone level (settings): the sender thread leaves the loudest frame
  since the last reading, the gate's threshold and its verdict behind a
  small lock; a level older than 250 ms reads as no microphone. The client
  counts the watchers (`MicWatch`, dropped with the screen), so an engine
  that was busy still learns the last state.
- Microphone test (UI-220): `MicPreview::Hear` plays the frames that would be
  sent on the chosen output, outside a call (`audio/hear_self.rs`). `MicTest`
  asks for it while it lives; a call that starts ends it, and the test does not
  come back after the call.
- Publish: once the room is live, keyed and secured and the microphone is
  not muted, the engine publishes it (`TrackSource::Microphone`, bounded at
  10 s, given up when the room goes). A publication the media server took
  unencrypted is withdrawn and counts as a failed publish. A failed
  publish (no publish grant, timeout) is reported once as `Error(Microphone)`
  and tried again after 1, 2 and 4 s while the microphone is unmuted (a
  muted or deafened call waits for the unmute, which tries at once). After
  the fourth failure in a row the client hears `MicrophoneNotSent(true)`, which
  the microphone button shows, and the tries go on every 30 s. A restored
  connection tries at once. A mute or an unmute ends that state and counts from
  zero, so a failure after it is reported again. See
  "Send slot on new tracks" for the key slot order.
- Right to speak (D-257): a user who may not speak, everyone in the AFK
  channel and a user a moderator muted have no microphone right on the
  media server. The room reports it at the join and on each change; the
  engine publishes nothing without it, ends its publication when it goes
  (the media server did already, G-611) and publishes a new one when it
  comes back, and tells the client with `ListenOnly`.
- Bitrate: the server's `voice_config` reaches the engine as
  `SetMicBitrate` and counts from the next publish on, kept to what Opus
  takes (6 to 510 kbit/s); without one the SDK's 48 kbit/s stays.
- Mute and deafen follow the current client: deafen also mutes the
  microphone; a mute keeps the publication and mutes the track in place,
  stops sending at once and closes the capture device (the OS in-use
  indicator goes out); an unmute reopens it. A call that starts muted
  publishes on its first unmute. Each call starts muted and deafened in the
  engine (nothing captured, published or played) until the client sends
  `SetMuted` and `SetDeafened` for it; the orchestrator sends both right
  after every `Connect` (D-59), so a control that reaches the engine late
  leaves the call silent rather than open.
- Playout: each subscribed remote microphone track (`TrackSubscribed`,
  forwarded by the room's event task) gets a reader task in the engine's
  own `JoinSet` that copies the `NativeAudioStream`'s 48 kHz mono frames
  into an `rtrb` ring of its own (250 ms; a full ring drops the newest
  audio while no device plays). The output callback (20 ms period asked
  for) mixes every ring with the current client's rules: a ring plays only
  once it holds 30 ms, primes again after running dry, drops its oldest
  audio back to 30 ms above 200 ms, and trims a backlog that stays above
  30 ms plus one period for 2 s. The mix follows the clock of the output
  device by taking a few samples more or less than it plays, so the rings
  neither run dry nor fill up over a long call (D-513). Peers, gains (per user, 0 to 200 %, 0 is
  the local mute; kept for the call so a later track plays at it) and
  deafen (silence, rings emptied) reach the callback on a command ring; a
  removed ring goes back on a return ring and is freed off the audio
  thread. While no device plays nothing drains the command ring; commands
  it has no room for wait on the control side (each track once, each
  gain and deafen at its latest value, an add and its remove cancel out)
  and go first when room appears, so no add, remove or gain is lost. A
  person's volume and the output volume together play a voice twice as loud
  at most, and a shared sound never louder than it is
  (`audio/loudness.rs`); a mix that still goes over full scale is turned
  down for that moment by a limiter, without added delay, and not cut off.
  Everything plays on the front pair, mono on both; a mono device
  gets the mix as is. The output callback takes the mixer with `try_lock`:
  during a device switch the new stream can run next to the old one for a
  moment and plays silence for that period.
- Encrypted tracks only (E2E-5): a remote microphone track is played only
  when its publication's `encryption_type` is the call's scheme (`Gcm`) and
  the SDK holds a receiver frame cryptor for it (`classify_subscription` in
  `room/livekit/checked.rs`, fed by the cryptor table's lookup in `forward()`). Any other (a publication the server relays
  in the clear, or another scheme) is unsubscribed in the SDK, never read,
  and reported as `RoomSignal::RemoteAudioRefused`; the engine logs one
  warning (no participant, no URL) and tells the audio side with
  `MediaEvent::TrackRefused`. A played track is `MediaEvent::TrackPlayed`.
  The SDK's frame cryptor states (`RoomEvent::E2eeStateChanged`) arrive as
  `RoomSignal::E2ee`, are logged when they report a failure, and reach the
  audio side as `MediaEvent::E2eeState`, from the subscription of the track
  on. The cryptor itself is there before the track's first packet (D-501), so
  what a jitter buffer holds until its reader starts was decrypted too. That
  goes for a section of the media connection that gets another ssrc as well:
  its track ends and comes again (`TrackUnsubscribed`, `TrackSubscribed`).
  `AudioIo::media_event` does nothing
  by default; `SystemAudio` ignores it. Neither signal is a call output or
  changes the call: they are diagnostics for tests and, later, a stats view.
- A track that ends (`TrackUnsubscribed`) has its reader aborted and its
  ring removed. A lost room releases everything it fed (publish in flight,
  capture into its track, every reader and ring) before it is closed; the
  next room publishes and plays again from new rings, so a reconnect never
  mixes the old room's audio into the new one.
- Devices: `devices()` returns the last list (input and output, the
  default first and marked) and asks the thread to list again, so a later
  call sees hot-plug changes. `select` applies at once to running streams
  and to the next call. A chosen device that is missing falls back to the
  default. Stream errors are sorted by kind: underruns, overruns, a
  refused realtime priority and a device format change leave the stream
  running and are counted (logged at most once a minute per direction);
  any other error closes it. A closed stream reopens on its device or the
  default after 250 ms, doubling with each break; a device whose stream
  breaks 5 times within a minute, or that does not open, is skipped: the
  thread falls back to the next usable device (the default first, never
  a second stream on the device already playing) and, while that
  fallback plays, does not try it again until it leaves the device list
  and returns, the selection changes or a new call starts. When nothing
  plays for that direction, skipped devices are tried again after 15 s,
  so a device that was only briefly unavailable (sound server starting,
  a Bluetooth profile switch, a busy device) comes back on its own. Every 2 s during a call the
  thread lists again, follows a moved default while none is chosen and
  returns to a chosen device that came back. When no device of a kind can
  be used, the call gets `Device(DeviceReport)` once: `Missing` when none is
  listed, `Failed` when some are but none can be used, `Refused` when that is
  because the system keeps them away from the app. A stream that then
  runs for 3 s is reported `Working`. A device that went away (also
  while muted, and also when its stream reported nothing) or kept
  stopping while another one took over is reported `Switched`; following a
  moved default, or going on with the chosen device, is not reported.
  Warnings are logged at most once a minute per direction.
  A chosen device that is not there or does not open while another one plays is
  reported `Switched` once in a call. A device thread that ended is started again with the
  next call.
- A microphone that opens and never sends a sound (a Bluetooth headset whose
  call profile did not start) is given up after 5 s and counts as one that
  did not open, in a call, a recording and the microphone check. Its start
  is left waiting on a thread of its own, at most twice on one device; the
  device opens again once a start came through. The speaker opens before the
  microphone, so the call is heard meanwhile.
- A user without a microphone can ask for one again
  (`VoiceDirective::RetryMicrophone`): the devices are listed anew and the
  refused ones tried at once. What was reported stays until one works.
- Sound-server restart (D-259): the 2 s listing notices that the
  connection is gone (or that a better backend is up), connects anew and
  opens both streams on it. A connection attempt that failed is not
  repeated for five times as long as it took.
- PulseAudio monitor sources are not listed as microphones.
- Speaking: the voice gate's verdict (from the `CaptureStage`) reaches the
  engine as an `AudioEvent::Ring`; the engine reports the ring to the call
  as `OutboundSignal::Speak` with the current client's rules (on change,
  again every second while lit, silence never repeated, a call that heard
  nothing is told only once the ring lights; a mute darkens it). With no
  gate there is no verdict and nothing is sent, as in the current client:
  listeners use the media server's speaker detection; a gate that stops
  deciding while the ring was reported sends `Speak(None)` once, so they go
  back to it.
- Who speaks (D-250, `engine/speakers.rs`, the rules of the current client's
  `roomSpeakers.ts`): the media server's detection with a 200 ms hold,
  replaced for a member by its own `voice_speaking` report for 3 s (a lit
  ring is repeated every second). A muted member, by themselves or a
  moderator, is never lit, and one who left is dark at once. The user's own
  ring is the gate's verdict where one runs, else the detection. The whole
  lit set goes out as `VoiceOutputKind::Speaking` when it changes, only
  while in the room; it starts from nobody after a join, a rejoin and a
  reconnect, as the client clears its copy when the call is not connected.
  The room reads the set from every participant, not from the SDK's event
  (G-610). A `voice_speaking` frame is dropped, never parked and never
  rebuilt, when core's voice queue or the engine has no room.
- Statistics (D-251, `room/stats.rs`, the rules of `connectionStats.ts`):
  read every 2 s in the live room with a 2 s bound; round trip (the
  smallest any candidate pair measured, `None` until one did), audio loss
  over the most recent stretch of at least 200 packets (the worse of both
  directions) and the audio bitrate sent. A reading never blocks the engine
  and ends with its room.
- Not ported yet: unsubscribing remote audio while deafened and the mic
  test.
