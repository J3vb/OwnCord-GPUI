# 9. Media architecture

## 9.1 Engine

One engine for both OSes: the LiveKit Rust SDK with prebuilt libwebrtc, in
`owncord-voice`, behind `trait VoiceEngine` (`owncord-voice-api`). It started from
the Linux native voice modules of the current client, copied with source path and licence header, stripped of the
command layer. Windows uses the same code with Windows device and capture
backends.

LiveKit version: `livekit =0.13.0` (D-07). Shared music and share sound need stereo, which 0.13.0
cannot negotiate, so the crate carries a small patch (D-291).

## 9.2 Call ownership and routing

```
UI: join(channel) ─► client VoiceOrchestrator ─► core: voice_join{channel, user_initiated} ─► server
                         ◄─ voice_token (matched to the one outstanding join) ◄─
client ─► engine: VoiceDirective::Connect { owner: VoiceOwner, url, token, initial_role, devices }
engine ─► client: VoiceOutput { owner, Frame(announce|offer|speak|watch) | State | Stats | Error }
core   ─► client: VoiceInbound { session_id, ... }  (ordered, lossless)
```

- `VoiceOwner { session_id, channel, join_attempt, request_id }`. The router
  drops every `VoiceInbound` and `VoiceOutput` that does not match the current
  owner. Leave bumps `join_attempt`, so a `voice_moved` queued before the leave
  cannot rejoin.
- `CallOwnership` per account: `HeldHere(VoiceOwner)`,
  `ElsewhereOnAccount { channel }`, `None`. The UI shows "in a call on another
  device" for `ElsewhereOnAccount` with a "move call here" action.
- Rules:
  - One `voice_join` outstanding per session; a `voice_token` is accepted only
    for the outstanding join (by request `id` where the reply carries it,
    otherwise by channel plus the single outstanding join).
  - `user_initiated: true` only for a user click; automatic rejoins omit it.
  - A switch is one `voice_join` (D-254): the server checks the new channel
    first and leaves the old one itself, so the held call goes on until the
    token for the new channel comes. A refusal, or no answer within 15 s,
    leaves the held call as it was; with no call held, or when an earlier
    join was granted meanwhile, an unanswered or refused join is also taken
    back with a `voice_leave`. A grant for another channel that comes after
    its join was given up ends the held call, since the server moved the
    user out of it, and is left too. A join whose socket drops before the
    answer is given up the same way; out of a held call, a `ready` or
    replayed `voice_state` that shows the user in its channel means the
    server made the switch, and the client leaves and joins there once more
    for a token. A call held on another
    session's server gets its `voice_leave` only once the new token is here.
  - `voice_disconnected` "Call moved to another device" sets
    `ElsewhereOnAccount` and never triggers a rejoin.
  - Whatever ended a media room, the engine joins it again with the latest
    token for up to 5 min (D-256): a user who is out of the channel hears
    that over the OwnCord socket. When it gives up, or the key exchange
    fails, the orchestrator ends the call, sends its `voice_leave` and tells
    the user; with a join outstanding the leave waits for that join's
    refusal, so it cannot end what the join is granted.
  - `voice_leave` is sent when `HeldHere` and the user leaves, and for a join this client gave
    up on (left before its token, a token for no outstanding join, a
    teardown with the join outstanding); on a socket without a membership the
    server ignores it. A `ready` or `voice_state` that lists the user in voice
    without a local call sets `ElsewhereOnAccount`, never a leave.
  - The server ending the call ends `HeldHere` without a `voice_leave`: a
    `voice_leave` broadcast for the user in the held channel (one that
    belongs to an earlier stay in it is ignored). The user's own
    `voice_state` for another channel, with no join outstanding and not
    within 5 s of a resume, ends it as a call moved to another device. A
    switch can overtake such a row: one for a channel the user was in before
    is passed over until the `voice_leave` there, 10 s at most.
  - Core reads who is in a channel from a `voice_roster` only between the
    `voice_token` and the `voice_config` of a join; after a resume the frame
    brings keys and watch sets.
  - A drop the server did not wait for (D-255; it keeps a call 15 s) is no
    end: a `ready` roster without the user, or their own `voice_leave`
    replayed within 5 s of a resume or while the media room is lost too, is
    followed after 1 s by one join without `user_initiated`. When a
    `voice_state` in that second shows the user in a call on another device,
    the call is there now and no join follows. A join that gets no answer, or
    a refusal that passes (the media server is not up yet), is made again for
    up to 5 min; the call shows as joining meanwhile, and the user can leave.
    Any other refusal, or a `voice_disconnected`, ends the call and tells the
    user. After more than 5 min without the server, time asleep included, the
    call is over instead (D-515).
  - A `voice_moved` rejoins the
    new channel with one ordinary `voice_join`, also when it answers the
    session's outstanding join (a join-to-create hub is answered with
    `voice_moved` reason `temp_room` and no token; a held call goes on
    until the room is granted). Any join clears the
    rejoin a server-side leave on another session still expected.
  - A `voice_leave` that finds the session's command queue full stays
    pending: it is queued before that session's next join, on its next
    signal, or at teardown, where one that cannot be queued is owed.
  - A call signal for the held call that the engine refuses as busy is
    rebuilt by a resync the orchestrator asks core for; a refused offer
    makes it lossy, so the engine announces again (D-52). Any other
    refused directive is kept in order and handed over first, retried on
    the next directive, core signal or a backing-off timer.
  - Media reconnect and rejoin recovery apply only to `HeldHere`.
  - `voice_disconnected` from a session that does not own the call, and
    `voice_moved` from a session that neither owns the call, has a join
    outstanding nor had its call ended by the server in the last 15 s, are
    ignored for the call.
- libwebrtc and audio devices initialise on first join only. The device
  callbacks run at raised priority on Windows, not on Linux (D-514).

## 9.3 Signalling TLS

livekit-net 0.2.0 offers a process-global hook (`set_ws_client`,
`set_http_client`; first registration wins). Requirements:

- `owncord-transport` registers both clients once at startup, before any
  `Room::connect`.
- One registered client serves every server, so it looks up the pin by the URL's
  host key and refuses hosts without a pin.
- Before every join, `has_ws_client() && has_http_client()` is asserted; a
  failure refuses the join.
- LiveKit's own TLS features stay off, so the SDK cannot dial `wss` by itself
  (fail closed); `deny.toml` bans enabling them.
- Media (DTLS-SRTP) is not pinned; confidentiality comes from E2EE.
- `LiveKitClients` (D-54) checks each URL before it dials: `wss`/`https`
  only to a host key with a pin; plain `ws`/`http` only to a loopback IP
  in a test (NET-2); no userinfo. The pin is read at each
  connect, so a confirmed, changed or forgotten pin applies to the next
  one. A first-use or changed certificate fails the handshake; the prompt
  is the server connection's to raise, never the voice join's. Signalling
  frames are capped at 4 MiB and HTTP replies at 1 MiB; every HTTP status
  is returned to the SDK, a redirect is never followed; the SDK's
  `Accept-Encoding` is dropped, so replies come back uncompressed. A send
  that fails or times out closes the connection, and `close` ends a pending
  receive. Errors never carry the URL (its query holds the access token),
  and the network libraries' own logs stay capped at `warn` even when the
  media cap is lifted (`NETWORK_TARGETS`), since their trace output prints
  whole requests.

## 9.4 E2EE

- `owncord-crypto` (pure, golden vectors from the current client's
  implementation): identity keys and P1363 signatures over
  `"owncord-voice-e2ee-announce-v1" || userId || ephemeral pubkey`; per-join
  ECDH P-256 with a reusable private key; HKDF-SHA256 (salt
  `"owncord-voice-e2ee-v1"`, info per offer version); AES-256-GCM offers v1, v2
  and v3 with all stateless receive checks (version, slot <= 1, reserved
  flags, epoch range, v3 binding, a minimum layout per peer); safety numbers;
  pin sets. Offers are wrapped for and opened from a `VerifiedPeer` only,
  which only a verified announce produces.
- `owncord-voice::e2ee` key-holder state machine (port of the current client's
  logic; owns the per-peer epoch rollback check and requires v3 offers from a
  peer that announced `bound_offers`), driving the LiveKit key provider (`EncryptionType::Gcm`, shared key =
  UTF-8 bytes of the base64 room key, ratchet window 0, failure tolerance -1,
  slots 0/1 validated before every SDK call).
- Roster events reach the machine in order through `VoiceInbound`: the roster
  diff on a full `ready` and replayed `voice_state`/`voice_leave` become
  explicit join and leave events, so rotation on leave and holder changes are
  never missed across a reconnect. After every frame that changed it core also
  compares its roster with what it signalled so far and signals the
  difference, so the machine and the screen always have the same people in the
  call.
- A peer's announce without its own `identity_public_key` reaches the engine
  with the member's published key (the protocol's verify rule), and again
  when that key changes; a key the announce carries is never replaced
  (D-52).
- The holder is re-derived from the roster (lowest user id) on every join and
  leave; `voice_token.is_key_holder` only sets the initial role.
- After every `auth_ok` while the call is held here: re-announce, recompute the
  holder, re-offer to every peer if holder. Announces and offers are not queued
  while the socket is down; they are recomputed after reconnect.
- The staged-switch timer (about 2 s) and the rotation timer belong to the join
  attempt and die with it. Invariant (tested): every join attempt uses a new
  ephemeral key, so a late offer meant for a previous call cannot decrypt.
  A member whose holder sends no new key after somebody left asks with a new
  one as well.
- Somebody who speaks without a decoded sound has the key exchanged again and is
  told to the user (D-508).
- Interop: golden vectors per PR; live calls against the current client
  (`tests/interop`, D-58) on path-filtered PRs and nightly, and as a required
  manual check for voice PRs.

## 9.5 Audio

- Capture: `cpal` (WASAPI; PulseAudio protocol with ALSA fallback) -> 10 ms
  frames -> libwebrtc APM (echo cancellation, noise suppression, gain
  control) -> RNNoise (`nnnoiseless`: the enhanced suppression) -> input volume -> voice gate,
  which the speech models of `owncord-speech` open (D-710) ->
  `NativeAudioSource` (D-258). What the output plays reaches the echo
  canceller over a ring; no device callback calls libwebrtc.
- Playout: one stream per remote audio track -> per-peer ring (prime 30 ms, cap
  200 ms, drop oldest back to prime, 2 s backlog trim) -> mixer with per-user
  volume and local mute -> `cpal` output at a 20 ms period (constants of the
  current Linux path).
- The SDK's device module is not used (per-track gain and a capture hook are
  needed). Callbacks use wait-free rings.
- Hot-plug, default-device following, mic test and app sounds are ported.
  A sound-server restart is survived: the backend connects anew and both
  streams open again (D-259).

## 9.6 Video into GPUI

```
VideoView (tile, pop-out) ─► size wanted ─► engine ─► media server sends the copy that covers it
NativeVideoStream (libwebrtc) ─► reader task ─► newest frame of the track
                                                       │ unparks
VideoView::take ◄── one BGRA picture per view ◄── `oc-video` thread (scale, convert, turn)
```

- `VoiceEngine::video` hands out `VideoViews` (`owncord-voice-api`, D-280).
  Each place that shows a camera or a screen opens a `VideoView`, tells it its
  size in pixels (`None` while it is not visible), waits on `changed` and
  takes the newest picture. A source is received only while a view of it is
  open, once for all its views; a tile and its pop-out share a stream.
- Nothing queues. A track keeps its newest frame, and a view gets the next
  picture after it took the last one, so a slow screen costs frames, never
  memory or delay. A feed belongs to one subscription: pictures of one that
  ended or was replaced no longer reach the views.
- What the views want reaches the room at once when it is more, and after
  500 ms when it is less (smaller, hidden, closed), in steps of 32 pixels. A
  source nobody looks at is paused at the media server, not unsubscribed
  (G-643); one nobody opened is never subscribed.
- Only publications encrypted with the call's scheme are received (D-257);
  the view of any other says `Refused`.
- **Path B (stock GPUI, spike and early phases):** `oc-video` scales and
  converts I420 to BGRA at the view's pixel size. Each picture
  becomes a new GPUI render image (GPUI allocates a new image id and atlas
  entry per image); the previous one is released explicitly with
  `Window::drop_image`. Path B allocates per frame; simulcast layer choice and
  tile-size conversion keep it cheap. B9's zero-allocation target does not
  apply to path B.
- **Path A (three plane textures and a shader):** only through an upstream GPUI
  API for external textures; not by patching GPUI's renderers. Phase 5 at the
  earliest.
- **Path C (zero-copy native buffers):** phase 5 at the earliest, only if
  measurements demand it.
- Ceilings (16,384 px side, 8K) before allocating. Local previews use the
  same path, capped to tile size and 30 fps.
- Pop-out tiles are separate GPUI windows with a view of their own.
- How a stream goes (rate, codec, loss, what holds one of the user's own back)
  is read from its counters once a second, and only while an `InfoWatch` of it
  is open (UI-183).
- The call announces the video formats libwebrtc finds a decoder for on this
  PC, out of VP8, H.264 and VP9 (D-281).

## 9.7 Capture

| Source | Linux | Windows |
| --- | --- | --- |
| Camera | GStreamer (v4l2/PipeWire), ported | Media Foundation, our own reader (D-283) |
| Screen and window | Our own pipeline (D-290): portal and PipeWire on Wayland, X11 with in-app picker, GStreamer encoders | Our own pipeline (D-290): WGC or DXGI with in-app picker, Media Foundation hardware encoder |
| App audio | PulseAudio protocol per-app capture (X11), session audio on Wayland | WASAPI process loopback (ported) |
| Music share track | ported | ported |

Codecs as today (VP8 default, H.264, VP9; AV1/H.265 gated); a shared screen is
H.264 where the graphics card makes it. The screen pipeline: `docs/architecture/screen-share.md`.

## 9.8 Other media

- Inline audio attachments and voice messages: `symphonia` + `cpal`. Recording
  a voice message: the capture path of 9.5 on a stream of its own, encoded with
  `opus-pure` while it records (D-471).
- Videos in messages: `owncord_client::videos` reads and decodes them (D-700),
  by the clock of their sound (D-702). They play in their message or over the
  whole screen, by the player of the audio clips (D-703, UI-250).
- Animated GIF/WebP: lazy frame decoding a few frames ahead, caps per
  animation; plays while on screen, for ten seconds in a message (D-218).
