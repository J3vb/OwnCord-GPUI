# Screen share pipeline

How this client captures a screen or a window, makes video of it and hands that
to LiveKit. Decision D-290. Built so far: section 9, steps 1 and 3.

## 1. Outcome

We build our own pipeline from the screen up to the finished video. LiveKit
keeps the part after that: packets, encryption, resending, the bandwidth
estimate and the media server.

```
            owncord-platform::screen (one thread per share)         owncord-voice
 source ─► capture ─► newest picture ─► scale, NV12 ─┬─► GPU H.264 ─► pre-encoded track ─► LiveKit
 screen,   WGC or     (one slot)        on the GPU   ├─► read back ─► normal track (VP8, VP9, H.264)
 window    DXGI                                      └─► small picture ─► own preview
```

- **Fast lane:** pictures stay on the graphics card until they are H.264. Used
  when the card can encode, everybody in the call shows H.264, and the backup
  copy and the test modes are off (their default).
- **General lane:** the same scaled pictures are read back and go through
  libwebrtc's software encoders, as the camera does. Used in every other case.

Capture, scaling, pacing, the picker and the preview are shared by both lanes.

## 2. Why not something else

| Option | For | Against |
| --- | --- | --- |
| A. libwebrtc `DesktopCapturer` (the earlier plan in architecture 9.7) | Least code | Copies every full-size picture into normal memory; `webrtc-sys` 0.4.0 has no hardware encoder on Windows, so 1080p60 is software encoding beside a game |
| **B. Own pipeline into the SDK's pre-encoded track** | Nothing is copied but the finished video; any graphics card vendor; public SDK API, no patch | One layer per track; frame rate, size and still screens are ours to handle (section 5) |
| C. Own encoder inside a patched `webrtc-sys` | Simulcast, libwebrtc's own adaptation | Own C++ in libwebrtc, rebuilt for each platform and redone with each SDK bump |
| D. `livekit-capture` | Maintained by LiveKit | Developer preview, needs SDK 0.15, its encoded source is GStreamer, which we don't ship on Windows |

C stays open for later if one layer turns out to be too little.

## 3. What was tested

`probes/share-encoded`, 2026-12-23, Linux container without a graphics card,
`livekit` 0.13.0, LiveKit server 1.14.0, the web client's livekit-client 2.26.3
in Chromium, frame encryption on (GCM). The video was made beforehand with x264
(1080p60, High profile), so this proves the way into LiveKit, not capture or a
graphics card's encoder.

| Case | Web viewer | Web viewer who joins later | Rust viewer |
| --- | --- | --- | --- |
| One slice, 4-byte start codes | 635 of 636 pictures, no freeze | first picture after 0.17 s | plays |
| Four slices, 4-byte start codes | 637 of 637 | plays | plays |
| One slice, 3-byte start codes | nothing, decryption fails | nothing | nothing |
| Still screen, nothing sent | | first picture after 9.99 s, when the screen moved again | |
| Still screen, 2 pictures a second | | first picture after 0.95 s | |
| Nobody watches for 8 s, pictures keep going | | first picture after 0.28 s | |

In the last case the SDK kept reporting the layer as active while nobody watched,
so that is no sign of an audience.

A clip that an NVIDIA card made with step 1's test program (1080p60, High
profile) plays the same way: 669 of 670 pictures and no freeze, and 0.19 s to
the first picture for one who joins later.

The whole client, 2026-12-24, same container: the engine with its control loop,
frame encryption, an OwnCord server, LiveKit and the current web client. The
video came live from a software encoder that takes a size, a rate and keyframe
asks as a card does: 1080p60 at up to 9 Mbit/s.

| Case | Web viewer |
| --- | --- |
| Plain | 60 pictures a second, no freeze |
| 3% of the packets lost on the way up, and on the way down, 20 s each | 60 pictures a second, no freeze, no keyframe asked |
| 1080p to 720p and back, in one track | the new size after 0.10 s and 0.09 s, no freeze |
| Watches again after 12 s | first picture after 0.21 s |
| Watches again after 24 s, when the encoder rests | first picture after 0.52 s, then every picture |
| The upload drops from more than 8 to 3 Mbit/s at once, 40 ms round trip, 200 ms of queue | stops for 2.0 to 2.5 s, then 60 pictures a second in 720p and 540p. The general lane there: 3.4 to 3.7 s, then 25 to 50 pictures a second in 1080p |
| That upload is free again after 8 s | 60 pictures a second after 17 s, 720p after 19 s |

Not tested: a game beside it, the encoders of AMD and Intel, H.265.

## 4. Parts

`unsafe` and the `windows` crate are only allowed in `owncord-platform`
(architecture 2.4), and `livekit` only in `owncord-voice`. That is the split.

### 4.1 `owncord-platform::screen`

```rust
pub fn sources() -> Result<Vec<Source>, ScreenProblem>;   // screens and windows, without our own
pub struct Share { /* owns the thread */ }

pub struct Shape { pub max: Size, pub fps: u32, pub bitrate: u32 }
pub struct Request { pub source: SourceId, pub shape: Shape, pub cursor: bool, /* .. */ }

pub enum Event {
    Started(Started),    // the card, the encoder and the sizes; again after a restart
    Encoded(Encoded),    // H.264 of one picture, with its times
    Ended(ScreenProblem),
}

impl Share {
    pub fn start(request: Request, sink: impl FnMut(Event)) -> Result<Self, ScreenProblem>;
    pub fn set_shape(&self, shape: Shape);
    pub fn keyframe(&self);
    pub fn rest(&self, rest: bool);          // nobody watches
    pub fn silent_for(&self) -> Duration;    // for the watch on a thread that hangs
    pub fn stop(self, most: Duration) -> bool;
}
```

`Request` also says what comes out: video, or pictures for the general lane
(`Event::Picture`). `makes_video()` says whether video can be asked for at all:
on Windows. Beside video, `Share::preview` gives pictures of at most 1280x720,
15 a second, for the user's own tile while that is on the screen (D-296).

Commands overwrite each other (one slot per kind). Dropping `Share` ends the
capture; a thread that hangs in a driver is left behind, not waited for, as
the camera reader does (D-283). Such a thread keeps its encoder and device, so
after three in a minute no new one is started (section 6).

**Windows**

- Capture: Windows Graphics Capture. DXGI Desktop Duplication when that cannot
  start, for whole screens only: for a window it would also show what lies on
  top of it.
- Scaling and NV12 (limited range; BT.709 for the encoder, BT.601 for pictures,
  D-292): the D3D11 video processor. A card without one gives its pictures as
  they are, and `owncord-voice` scales them.
- Encoder: Media Foundation's hardware H.264 encoders, which NVIDIA, AMD and
  Intel all install with their driver. Low latency, no B pictures, constant
  bitrate with a small buffer, profile and level set by us. They take several
  pictures at once and answer later: whether a picture is a keyframe is read
  from the output, never assumed from the request. Functions looked up at run
  time (G-649).
- Every encoder's output is made alike before it leaves the crate: SPS and PPS
  in front of each keyframe, no delimiters, SEI or filler, 4-byte start codes.
- The game and the scaling step share the graphics card. The share's device asks
  for a higher thread priority (`SetGPUThreadPriority`), without elevation; what
  that gains is measured in step 2.
- Everything runs on the graphics card the screen hangs on, on most laptops the
  integrated one. When that card has
  no encoder the general lane is used; copying to a second card is left out.
- The picker of Windows (D-681, `windows/picker.rs`), when the user wants that
  one: the share's own thread asks and waits for the answer, and stops waiting
  when the share ends.
- Never: hooks, code in another process, reading its memory, elevation.

**Linux**

- Wayland: the ScreenCast portal (`ashpd`, in the workspace already), pictures
  through GStreamer's `pipewiresrc`, which needs the package
  `gstreamer1.0-pipewire`. The desktop's own dialog takes the place of our
  picker, and only the desktop knows what was picked. It asks again for every new
  share, also when a lost call is joined again. The desktop is told how many
  pictures a second are sent, so it makes no more; another rate is a new stream
  of what was picked, without a question.
- X11: our own reader with our picker (D-294).
- Encoder (step 6, after its own hand test): `vah264enc` or `nvh264enc` when installed. Sharing picture memory
  between PipeWire and the encoder differs per driver, so a pipeline that does
  not start within two seconds is built again through normal memory, and after
  that in the general lane.

### 4.2 `owncord-voice`

- `room/video_track.rs`: a second way to publish, `NativeVideoSource::new_encoded`
  with `VideoEncoderBackend::PreEncoded` and `simulcast: false`.
- `engine/task/share_screen.rs`, beside `camera.rs`: wanted state and the lane
  choice. Both use `publish_video.rs`: format choice from the same `Viewers`,
  the 75/25 split of the upload cap, publish, retry and withdraw (D-292).
  `voice_screenshare` goes out as in the current client.
- `screen/control.rs`: the control loop of section 5. It has no platform code, so
  it is tested with a made-up encoder and a clock we move by hand.
  `screen/drive.rs` asks it every 16 ms and tells the capture.
- The preview is a `VideoView` like any other, fed by `Share::preview`; the
  SDK gives black pictures for a pre-encoded track of our own.

### 4.3 Sound

Unchanged from architecture 9.7: WASAPI process loopback and PulseAudio, ported,
as a track of its own. It does not go through this pipeline.

## 5. What we have to do ourselves

libwebrtc does these for its own encoders. For a pre-encoded track it does not.

| Job | Rule |
| --- | --- |
| Start codes | Always 4 bytes, whatever the encoder wrote (G-650) |
| Still screen | Capture only delivers changes. After 500 ms without one the last picture is encoded again, so at least 2 a second (G-651). Each time the device and the source are checked too, so a capture that died is not hidden by its last picture |
| Asks from LiveKit | Keyframe and rate asks are polled every 16 ms, not only after a picture: they come up shortly after one went in, and never without one |
| Keyframe asked | The first at once, also when nothing changed. Then at most one per 500 ms, and one per 2 s after three within 10 s, so one bad connection does not cost everybody's picture. Also forced after a reconnect. None is asked before the call takes pictures |
| Bitrate | The lowest of the quality's rate, our part of the upload cap and LiveKit's target. Down at once; up at most once a second and only from 10% more |
| Encoder over its rate | libwebrtc does not drop or correct for us, too much only adds delay. We measure our own output; more than 15% over for 2 s counts as too little bandwidth |
| Too little bandwidth | Crisp: fewer pictures first (30, 15, 5), then a smaller size. Smooth: a smaller size first (1080, 720, 540), then fewer pictures. A step back up needs 10 s of room, and each further one 3 s while they hold. After one that did not hold it takes twice as long, once however many steps down follow, up to 5 minutes. No step in the first 5 s, also of a new connection, while the estimate still climbs |
| Too slow a card | A picture that finds the encoder full is skipped before encoding, never after: a missing encoded picture breaks all that follow, and the SDK then holds everything until a keyframe. When more than a third is skipped for 3 s, a step down as above |
| New size | The output follows once the source kept its size for 500 ms, until then the picture is fitted into the old one. Then a new encoder and a keyframe, in the same track, at most every 2 s |
| Nobody watches | Known from `voice_watching`, which counts the first 16 screens a person watches. After 20 s, longer than the server keeps somebody with a lost connection in the call, capture stays open and only 2 pictures a second go out in the same publication, so asks still arrive. The capture itself slows down too, unless the user looks at their own tile. The first viewer gets every picture again at once, and the server asks for a keyframe |
| Encoder can't change its rate while it runs | Make it again with a keyframe, at most every 5 s |

Quality levels, their rates and sizes are the current client's
(`docs/parity.md` rows), Crisp 1080p30 and Smooth 720p60 by default. A size
stands for its number of pixels (D-295): at 1080p an ultrawide 5120x1440 screen
goes out as 2714x762, and an upright 1080x1920 one as it is. H.264 encoders stop
at about 4096 pixels wide, so at full size that ultrawide goes out as 3840x1080.

The test modes (D-721) reach libwebrtc's own encoders: whether the track is a
screen cast, and what gives way. So a share with one takes the general lane.

## 6. When something fails

| What | Then |
| --- | --- |
| No hardware encoder, one that cannot scale, or no output within 2 s | General lane |
| The user's own small pictures cannot be made | The share goes on without them |
| The encoder fails while it runs | Once again with a new encoder, then the general lane |
| The graphics driver restarts | New device, new capture, same track; after 3 failures in a minute the share ends with a message |
| No sign from the share thread for 2 s | A new thread, counted as a failure of the driver above |
| Someone joins who cannot show H.264 | General lane in a format everybody shows. The old track goes first, then the new one comes, as with the camera: the web client keeps one screen per person, so two at once would end in an empty tile. Viewers see a short stop |
| The backup copy is switched on | General lane, because it needs two layers |
| The user picks the source in the picker of Windows | General lane: going from video to pictures takes another capture, which would ask again |
| The window closes, the screen is unplugged | The share ends, with a message |
| The window is minimised | The last picture stays |
| The window is minimised when it is picked | There is no picture to send. After 3 s the user's own tile says so; picture and sound begin when the window is opened |
| Windows takes the screen away from Desktop Duplication | The last picture stays: for as long as a lock screen or a question for more rights is up, else for 5 s |
| The window is hidden for 3 s: its app was closed to the tray | The share ends, as when the window closes |
| The call reconnects | The share stays wanted and is published again, as the camera is |

## 7. Limits we accept

- One layer: everybody gets the same picture. A viewer with a slow connection
  gets hiccups instead of a smaller copy, unless the sharer turns on the backup
  copy. The current client has the same default.
- Changing lanes is a new track, so a short stop for everybody.
- H.264 only in the fast lane. H.265 may follow for screens above 1080p; AV1
  waits for livekit-client.
- HDR screens are shared in normal colours, which can look pale at first.

## 8. Tests

- No PC needed: the control loop (made-up encoder, clock by hand), start codes,
  sizes, lane choice, and the interop run: H.264 from a stand-in for a graphics
  card in the current web client, in two sizes, and from one lane to the other
  and back.
- The made-up encoder answers late, with several pictures under way, as the
  hardware ones do. Cases: an ask that arrives after the picture went in, a
  keyframe that comes out later than asked, an encoder that stops answering.
- Windows code against test pictures in CI. Its machines have no hardware
  encoder, so there Media Foundation's software encoder stands in. That one
  answers at once, so CI does not prove the hardware path; step 2 does. Both ways
  to capture are tried there on Windows' stand-in for a graphics card, which has
  no video part: scaling is left to step 2 as well.
- By hand, on a real PC: section 9, step 2. Aims: about 60 new pictures a second
  with a game running, at most 10% CPU, under 50 ms from screen to finished
  video.

## 9. Steps

Each is one PR or a short stack.

1. **Windows capture, scaling and encoder** in `owncord-platform::screen`, with a
   small test program that writes a `.h264` file and its timings. Starts from the
   capture code of J3vb/OwnCord and its experiment (#3241). Built: the program is
   `crates/owncord-platform/examples/share_test.rs`, and the "Test build" workflow
   uploads it as `share-test-Windows`.
2. **Gate: the hand test.** Step 1 on a real PC: without a game, with a game
   uncapped and capped, borderless and full screen, on every graphics card at
   hand. The files are then played through `probes/share-encoded` with encryption,
   to the web viewer, one who joins late and the Rust viewer. A dedicated card
   has to meet the aims of section 8; integrated ones are reported. If it misses
   them we stop here and look again before the rest is built.
3. **General lane** in `owncord-voice`: publish, retry, withdraw, format choice.
   After this a share works on every PC and for every viewer. Built for Windows;
   the interop run shows its colours and both modes to the current web client.
4. **Fast lane**: the pre-encoded track, the control loop, the switch between the
   lanes. Built, and run against the web client with packet loss, a change of size
   and a first viewer after a pause (section 3).
5. **Picker, share card and preview** on Windows. Drawn options first.
6. **Linux**: general lane first, then the fast one behind its own hand test. The
   general lane is built. Its tests run against a real X server and a real
   PipeWire with a stand-in for the desktop's dialog; a real Wayland desktop is
   tried by hand.
7. **Share sound.**
8. Later, only if wanted: smaller layers (option C), H.265, HDR.
