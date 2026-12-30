# Voice engine: design notes (phase 1 lane A)

How the pieces of an encrypted call fit, for review of the voice PRs
(architecture sections 7.4 and 9). Update this file in the PR that changes
any of it.

Audio is in [voice-audio.md](voice-audio.md), video in
[voice-video.md](voice-video.md).

## Crates and who owns what

| Piece | Crate | Notes |
| --- | --- | --- |
| E2EE primitives, pin sets, safety numbers | `owncord-crypto` | Pure; golden vectors from the current client's own code |
| Interface: directives, inbound events, outputs, `CallSecurity`, `PinBook` | `owncord-voice-api` | Frozen; changes go first in their own PR |
| `voice_e2ee_*`, `voice_roster`, `voice_speak`, `voice_watch` frames | `owncord-proto`, `owncord-core` | Core decodes and orders them with roster changes |
| Call ownership, routing both ways, identity key load, pin file | `owncord-client` | Orchestrator under one lock (see `session.md`) |
| Pinned LiveKit signalling (`set_ws_client`, `set_http_client`) | `owncord-transport` | Registered once at start; refuses hosts without a pin |
| Key-holder state machine, LiveKit room, audio | `owncord-voice` | Only `owncord-app` links it (D-13) |

## Identity and pins (D-51)

- The identity key is per `{host}:{userId}` in the keychain
  (`AccountKind::Identity`, KEY-6), created on first use. Until the call
  security is set, `join_voice` answers `VoiceNotReady`.
- `set_voice_security` parses the key and refuses it (`VoiceIdentity`) when it
  does not parse, is not the key the session sent in `auth`, or is for another
  user. Security set before `auth_ok` named the user is dropped if the user
  differs. A token that arrives with no security set is left at once
  (`voice_leave`), never held.
- The key is stored as base64 PKCS#8. A stored key that does not parse is
  left untouched and voice stays off for that account: replacing it would
  show this device to every peer as a new device. Forget removes it;
  sign-out keeps it.
- `ClientHandle::connect` loads the key when the session has an account
  and the app has set the peer pin store (`set_peer_pins`), before the
  session starts, so its `auth` carries the public key (E2E-3), and sets
  the call security right after the session is registered. It waits at
  most `ClientTimings::identity` (2 s): a slower keychain lets the session
  start without the key in `auth`, and the load goes on in its own task
  and sets the security when it lands (D-59). Loads run one at a time, so
  two sessions racing on a first sign-in agree on one key.
- Peer pins live in `<data>/identity_pins.json`, a versioned document whose
  `peers` map holds one pin set text per `{host}:{userId}` (the host as its
  server key, `owncord_parse::pins::identity_pin_key`), the same text the
  current client stores, so its pins can be imported (O-03). The import must
  merge the current client's legacy key spellings onto this key, and match
  an IDN host by its punycode form, or those pins are lost. The client
  keeps them in memory and one task writes them behind through the persist
  writer, waiting for the disk so a failed write is counted (G-201).
  `Persistence` opens the store over its writer, and its quit step
  (`Persistence::stop`) calls `PeerPinStore::flush` before it stops the
  writer, so a pin made just before exit is kept, also when the store's
  own write is still running (the flush waits for it, then writes the
  newest pins). The engine sees them through `PinBook` (never
  blocking). A file
  that cannot be read makes every read `Unavailable` and every write
  refused; a file from a newer build is read but never written.
- `PinBook::write` is compare-and-swap on the whole entry: it stores only if
  the entry is still what the engine read (`Conflict` otherwise, and the
  engine reads again). `Stored` means stored in memory; a failed disk write
  is the client's to report, and the entry stays in memory.
- When pins change outside the engine (the user confirms or removes a key),
  the client sends `VoiceDirective::PinsChanged` and the engine re-reads that
  user's entry.
- A peer is `Verified` (confirmed pinned key, good signature), `FirstSight`
  (new peer, pinned now), `NewDevice` (new key of a pinned peer, pinned
  unacknowledged and surfaced), `Unverified` (bad signature), `Blocked` (past
  five keys) or `StoreFailed` (pins could not be read or written). Keys go
  only to `Verified`, `FirstSight` and `NewDevice` peers (E2E-5).
- The user's own safety number is computed by the client from its own key;
  the engine does not report it.
- After a resync the core hands the engine the latest announce of each peer
  still in the call (`VoiceInboundEvent::Resync::announces`); `lost` says
  signals were dropped, and the engine announces again.

## Offers (D-50)

Offers are opened only from a `VerifiedPeer` (made by a verified announce)
and only in at least the layout the peer announced it reads: a peer that
announced `bound_offers` must send v3. The per-peer epoch rollback check is
the engine's, as it needs state.

## Signalling path (D-52)

- Inbound: core decodes `voice_e2ee_announce`, `voice_e2ee_offer` and
  `voice_roster` (states, then keys; watch sets have no consumer yet). Frames
  over the server's limits are dropped and counted. Core keeps the latest
  announce of each other user in this user's voice channel, keyed by the
  channel it was made in, and forgets it when that user leaves or changes
  channel, or when this user does. `Announce` is rebuilt by a resync (the
  stored announces ride on `Resync`); a dropped `Offer` sets `lost`. A
  signal dropped behind parked ones (a `Token` waiting for room) owes its
  resync after them, so the call the token makes still gets every key.
- An announce that carries no `identity_public_key` is handed on with the
  member's published key (the protocol's verify rule), filled when the
  signal or resync is built. When a member's published key changes
  (`member_join`, `user_update`, `ready`), core signals that member's
  stored keyless announce again with the new key. A key the announce
  carries is never replaced.
- The orchestrator hands announces and offers to the engine only for the
  call held by that session; with no call held they are counted and
  dropped. A resync becomes `VoiceInboundEvent::Resync` with the announces
  of the call's participants.
- A call signal the engine refuses as busy is owed to the held call: the
  orchestrator asks the owner's session for a resync
  (`SessionCommand::VoiceResync`, never lossy on core's side), and the next
  resync for that call settles it, lossy towards the engine when an offer or
  a lossy resync was refused (the engine announces again); a `ready` or
  roster update in between leaves it owed. A refused resync asks again only
  on a later core signal, a directive the engine took, or the client's
  retry task (50 ms, doubling to 1 s while anything is owed), so the two
  never trade resyncs while the engine stays full (G-205, G-207). Engine
  outputs ask nothing. An owed resync is dropped when the call ends.
- Any other directive the engine refuses (`Connect`, `Disconnect`,
  `Resumed`) is kept in order and handed over before anything else, on the
  next directive, core signal or retry; while one is kept, call signals are
  owed to the resync instead. Kept directives stay bounded: a `Resumed`
  replaces a kept one of the same call, and a `Disconnect` drops the kept
  `Resumed` of its call and, with a kept `Connect` of its call, is dropped
  with it (the engine never joined). A kept `Connect` holds its token until
  it is handed over (`EngineBusy` does not hand the directive back, so each
  directive other than a call signal is cloned before `submit`). Shutdown
  calls `VoiceOrchestrator::close_engine` before the engine's `close`: kept
  directives are dropped and nothing more is handed over.
- Outbound: an engine `Frame` is sent only when its owner holds the call
  now (else counted as stale), checked against the server's limits, and
  queued as `SessionCommand::VoiceFrame` under the orchestrator's lock, so
  it is ahead of that call's `voice_leave`. The frame needs no other command
  before it: the session writes it when the socket is open; otherwise it is
  dropped and counted, never queued: after a resume the engine announces
  again (`VoiceDirective::Resumed`).
- Each call frame carries its own request id, so an error answering it is
  never read as an id-less refusal of a join.

## Key-holder machine (D-55)

- `e2ee::E2eeMachine` in `owncord-voice` is a port of the current client's key
  exchange with no LiveKit, no async and no clock: the engine passes each
  `Input` with the current instant, carries out the returned `Action`s in
  order (`Send` a frame, `SetKey` / `SendWith` a slot, `ClearKeys`,
  `Secured`, `Unsecured`, `Peer`, `Refused`, `WaitsFor`, `HolderRefused`,
  `Failed`) and sends `Input::Tick` at
  `next_deadline()`.
- `JoinStarted` makes a new ephemeral key and resets every per-call state;
  nothing received before it or after `Ended` is kept. A holder makes the
  room key and announces; a member announces and waits 10 s, announces once
  more and waits 5 s, then fails closed, or goes on while a holder is silent
  (D-509).
- The lowest id of the roster, the verified announcers and this user takes
  the key (an announce can arrive before its sender's state). A full roster
  (`Roster`, `Resync`) is needed before the machine promotes itself. A
  holder stands down for a lower id once that one's announce verified or
  its offer is accepted, not for one that is only listed: the server keeps
  a member who lost the connection listed for 15 s. A new holder, and a
  holder whose keyed peer left, rotates. A snapshot drops every announcer
  and keyed peer not in it.
- Announces are checked with `owncord-crypto` and the `PinBook` (compare
  and swap, three tries). Only `Verified`, `FirstSight` and `NewDevice`
  peers keep a key; any other result drops the peer's key at once, which
  counts as that peer leaving (its key retired, a holder rotates).
  `PinsChanged` checks the peer's latest announce again; a member that
  trusts them from then on announces again. A key a peer
  moved off, or that left with it, is retired against replay.
- Offers: layout by the peer's capabilities, v3 required from a peer that
  announced `bound_offers`, a per-peer epoch mark (equal allowed, reset by
  a new ephemeral key). Of the keys that came for this client's ephemeral
  key only the last one counts when it comes again, whoever sends it; digests
  of the others, and of the keys made here, are kept to know them (1,024
  each). A holder can honestly offer one of the others: it lost the
  connection for a moment, somebody who joined meanwhile made a key, and it
  goes on with its own. So the member refuses that offer and asks at once
  with a new ephemeral key, which no earlier offer opens with; the answer
  counts, whatever key it brings. It does so for any verified sender, since
  the lowest id it knows can be away itself, at most once in 10 s
  (`REPLACED_KEY_WAIT`), announces again after that time when no answer came,
  and goes on sending meanwhile. Outgoing offers queue one per peer and are
  wrapped when the pacing budget allows, so a queued offer always carries the
  current key or is dropped. One goes only to somebody the roster shows, and
  to who comes into the running call once it showed them for 500 ms
  (`SHOWN_BEFORE_KEY`, D-504); a leave starts that over. Who is there when
  this user joins gets it at once.
- `Resumed` announces again; a holder offers every peer again, a member
  announces once more if no offer confirms its key within 5 s.
- After somebody with the key left, a member asks after 5 s, with a new
  ephemeral key. Another 5 s without an offer end its sending
  (`Unsecured`); it goes on asking every 10 s, and the next key is used at
  once (`Secured`). A new key ends the wait at once; the key the member has
  already ends it only when it comes for that new ephemeral key. The time
  runs from the first leave: a resume does not move it. A holder that stands
  down with a key still to make for a leave waits the same way.
- Bounds: 1,000 peers (roster, announces, keys, queue), 5,000 retired keys,
  60 offer timestamps.

## Engine (D-56)

- `owncord_voice::LiveKitEngine` is the `VoiceEngine` the app builds with
  `LiveKitEngine::start(runtime, servers, audio)`. One task owns every
  piece of call state: the current call (owner, signalling URL, token, the
  `E2eeMachine`, a copy of the keys in slots 0 and 1, the send slot) and
  its room. Nothing is shared with the task under a lock.
- `submit` is `try_send` on a queue of 256: `EngineBusy` when full; after
  `close` it accepts and drops. Outputs go out in order and wait while the
  client's queue is full. The output `send` is the one `select!` arm with
  a send in it, against the engine's stop token only: the rule against
  sends in `select!` (and the "never as a `select!` arm" note on
  `VoiceOutputSender::send`) is about losing a frame the client still
  reads; once `close` has started nothing reads outputs, and a client
  that stopped reading must not keep the engine from leaving its room.
- Directives for any owner but the current call's are ignored. `Connect`
  for a new owner ends the current call (`Error(Superseded)` for the old
  owner) before the new one starts. Mute, deafen, peer volume and devices
  go to the `AudioIo` seam (`owncord_voice::audio`, see [Audio](voice-audio.md));
  `NoAudio` lists no device and publishes no track.
- URL (TLS-7): the token's `url` is resolved against the session's server,
  which the app supplies through `SessionServers`. A server path becomes
  `wss://<server host>/path` (`ws://` for a NET-2 plain loopback server);
  an absolute `wss`/`https` URL must name the server's own host key; a
  plain `ws`/`http` URL is used only when it and the server are both on
  this machine (`validate_voice_url`). Anything else, or signalling
  clients that are not the pinned ones (`livekit_clients_ready`, checked
  at `Connect` and before every join), ends the call with
  `Error(Connect)`.
- Keys: the engine carries out the machine's actions in order. `SetKey`
  and `SendWith` update the slot copy and, with a room, the key provider
  (`EncryptionType::Gcm`, shared key, ratchet window 0, failure tolerance
  -1); the slot is checked against the provider's ring before every SDK
  call (G-021). The patched SDK keeps the send slot and sets it on the frame
  cryptor of every own track, also of those published later (G-057, D-501).
- Fail closed (E2E-5): the room is joined only after `Secured`, with every
  key the call holds; keys that changed while the join ran are put in
  again before `Connected { secured: true }`. A key the SDK refuses, or a
  machine `Failed`, ends the call: `Error(E2ee(..))`, then
  `Disconnected(ConnectionLost)`. On `Unsecured` the call stays up without
  sending: `MediaRoom::hold` closes the gate of every own track, and
  `Connected { secured: false }` shows the state of a call that waits for
  its first key, until `Secured`.
- Rooms: one per join, behind the crate's `RoomConnector`/`MediaRoom`
  traits (the LiveKit one in `room/livekit.rs`, a scripted one in the
  tests). Joins (bounded at 20 s) and closes (2 s) run as futures in the
  task's `JoinSet`, so directives keep flowing meanwhile. Each join has a
  cancellation token (a child of the engine's stop token) that ending the
  call fires, so a new call or `close` never waits for a hung join. A
  join given up or timed out drops the SDK's connect, whose room the SDK
  closes in a task of its own with no bound; the join stays counted for
  2 s after that, which usually covers that close, or 250 ms when the
  engine is stopping (G-214). A room is joined only when every earlier
  one of the same channel is closed or counted out that way, including one
  whose join finished after its call ended: two rooms with one identity
  would drop each other (G-213). Another channel is another room, and is
  joined at once.
- Media reconnect (section 9.2; the engine only ever holds a call held
  here): the SDK's own reconnects show as `Reconnecting` and `Connected`.
  One the SDK has not restored after 10 s is given up. A lost room,
  whatever the media server's reason, is closed and joined again with the
  latest token (D-256): after 3 s, four times after 6 s, then every 15 s,
  until 5 min after the loss; then the call ends with `Error(Connect)`.
  The 5 min start again only after a room stayed up for 30 s, so a room
  that drops right after each join still ends the call. A first join that
  fails is tried four times (after 1, 2 and 4 s). A kicked user hears it
  over the OwnCord socket, which ends the call at once.
- `close` stops the task: the machine ends (keys wiped), a running join
  is cancelled, the room is closed, and every join and close still running
  is awaited side by side (about 2 s at most, inside the 3 s shutdown
  budget of section 3.6); a room that finishes joining then is closed at
  once. A room stays with the engine until its close has finished, so a
  close cut short (the task was dropped with it in flight) starts again on
  the runtime. Dropping the engine stops the task the same way without waiting
  for it. A joined room that is dropped without being closed (a panic in the
  middle of a step) starts its own close on the runtime.
- A panic in the task ends the call with `Error(Connect)` and
  `Disconnected(ConnectionLost)`, so the client leaves it as it does a lost
  one. The task goes on with its settings after 1 s, so that a fault that
  shows at every turn keeps nothing busy, and the next join works.
- Send slot on new tracks: livekit 0.13 makes a track's sender cryptor
  inside `publish_track`, starting at key index 0 (G-057). The patched
  `E2eeManager` keeps the slot and the senders behind one lock: a new
  cryptor starts with the call's slot, and `set_send_key_index` moves
  every own one. It goes by the local tracks' own ids, so an identity or
  a track id that the server changes has no part in it, and every own
  track gets a cryptor whatever encryption the server's answer names.
  The engine sets the call's current slot on the room once more when a
  publish comes back, before it attaches capture to the track.
- After a full reconnect the SDK publishes the microphone again by itself.
  Captured frames go only to the publish of a track that was checked
  (`Gate`; the SDK counts its publishes), so the new one gets none before
  that; one without a frame cryptor (which is logged), or that the media
  server took unencrypted, is withdrawn. When the
  room is back the engine checks that the publication exists and publishes
  a new one if not (D-257).
- Receiving (D-257): automatic subscribing is off. The room asks for each
  microphone when it is published (and for those already there when it is
  joined), and only when it is published encrypted; cameras and screens
  only while a view wants them (see [Video](voice-video.md)). Music is not received.
  Of each microphone, shared sound, camera and screen of a user one
  publication is received (`room/newest.rs`): of the participant that joined
  last the one published last, and one that is not encrypted only when there
  is no other, to be refused. An older one that arrived is paused, not
  unsubscribed (G-643), and takes over when the newer one ends.
  A participant whose identity names no user is not received. When the SDK
  made the connection anew, everything asked for that does not arrive is
  asked for once more (G-861).
- libwebrtc starts with the first call, which asks it for its video formats
  before it joins; building the engine and `devices` never touch it.

## App wiring (D-59)

- At start, inside the runtime, `owncord-app` (`app.rs`, `voice/engine.rs`) opens
  `Persistence`, registers the LiveKit signalling clients over its
  certificate `PinStore` with the sign-in flow's options and address
  policy (`owncord_client::register_voice_signalling`, which answers
  whether our clients serve LiveKit, an earlier registration of ours
  included; a `warn` when another client was there first, after which
  every join is refused),
  builds `LiveKitEngine` over `SystemAudio::new()` and starts the client
  with `Client::start_with_servers`, then hands the client
  `Persistence::peer_pins`. An `identity_pins.json` that cannot be read is
  listed in `Persistence::problems` (`SavedDoc::IdentityPins`) and voice
  fails closed for the run; the sign-in screen names the file in a yellow
  notice (`SavedFileNotice::VoicePinsUnreadable`) and sign-in stays on.
  `UnavailableEngine` stays for tests above the voice crate.
- `SessionServers`: the client keeps `owncord_client::ServerMap`. A
  session's entry (`ConnectParams::server`, set by `over_transport`) is
  added in the registry section that makes the session visible, before any
  join can name it, kept while its socket drops and reconnects, and removed
  in the section that starts its teardown. The app and the interop peer
  hand it to the engine through a one-line `SessionServers` wrapper
  (`EngineServers`): `owncord-voice` cannot name a client type.
- The user's mute, deafen and per-peer volumes live in the orchestrator
  (mute and deafen per process, volumes per server, since user ids are
  per server). Volumes are saved on this device in
  `<config>/peer_volumes.json` (D-252): at most 1,024 per server, the least
  recently set evicted first, and a volume back at 100 % is forgotten. A
  file that cannot be read is left as it is and everyone plays at 100 %. The
  import from the current client adds the people not set here (D-395). How loud
  somebody's music plays is saved in the same file, in a list of its own; the
  volume of a shared screen's sound lasts until the app ends. Right after
  each `Connect`, a first join or any rejoin, the orchestrator submits
  `SetMuted`, `SetDeafened` and one `SetPeerVolumes` with every saved volume
  for that call, under the same lock, so they reach the engine in order behind
  the `Connect`; until the engine has them the call stays muted and
  deafened (see [Audio](voice-audio.md)); a
  change while a call is held goes to it at once. Kept (refused) controls
  collapse to the latest per kind, call and peer, and a `Disconnect` drops
  those of its call. The user bar's mic and deafen buttons set them
  (see "Voice UI").
- Own state to the server (D-120): while a call is held, a mute or deafen
  change also goes to the server as `voice_mute` / `voice_deafen`
  (`VoiceFrame::Mute` / `Deafen`), so the roster and other members see it.
  The orchestrator compares the user's own mute and deafen with what the
  server has: the last frame it queued for the call, else the user's row as
  the server last sent it, else a fresh row. On every join the server
  writes the row's own mute and deafen fresh (off) and restores a
  moderator's mute or deafen, so after the `Connect`, after a `ready` and
  after a socket resumed by replay (which
  gets no roster, so frames queued while it was down were never written;
  the current client's `wsHandlers.ts`) it forgets the frames it queued and
  restates any field that differs (`voicePeers.ts`,
  `restateSelfVoiceState`). Each token also asks core for a voice resync,
  so the user's row is recorded whichever of the token and the row came
  first; a resync comes on the same socket behind the frames already
  queued, so it keeps them as what the server has.
- Budget: the server takes two `voice_mute` and two `voice_deafen` a second
  from a user. The orchestrator keeps the send times of the last two of
  each kind; a frame over the budget waits, and the client's pacing task
  sends the latest value once the window allows (one undone in the
  meantime sends nothing). The user bar drops a third press within a
  second, as the current client's `RateLimiter(2, 1000)`, so presses alone
  stay within the budget. The two layers are deliberate: the press limit
  (two presses a second, shared by both buttons) matches the current
  client, and the orchestrator's budget (two frames per kind per 1.1 s)
  also covers restates and moderator lifts, which no press drives.
- Moderator mute and deafen (the current client's `moderatorAudioPlan`,
  `enforceModeratorAudioState`): the engine applies the user's own mute or
  a moderator's (`server_muted`), and the user's own deafen or a
  moderator's (`server_deafened`; a moderator's deafen also sets
  `server_muted`). On a lift the engine returns to the user's own state, so
  the mic opens only for a user whose own mute is off. A lift also clears
  the row's own fields, so the orchestrator restates the user's own mute
  and deafen then. While a moderator's mute holds no `voice_mute` is sent,
  and while a moderator's deafen holds no `voice_deafen`: the server
  refuses the lift, and a frame would make the moderator's state the
  user's own.
- Call status (D-120): the orchestrator publishes `CallStatus` on a watch
  (`ClientHandle::call_status`): `Idle`, `Joining` (the outstanding join,
  while no call is held: a switch shows the held call until it is granted) or `Held` with the call's `CallMedia` (the latest
  engine state, the last connect or key error, whether the call was ever
  connected, the round-trip time once the engine reports stats, and who
  speaks, this user included). It is published
  after the state lock is released, only when it changed. A call that moves
  to another device or ends goes back to `Idle`.
- Notices (D-253): what the user has to be told once goes out as a
  `VoiceNotice` on a queue of 16 the app takes once
  (`ClientHandle::take_voice_notices`): a refused join with the server's
  code (`None` when its answer was lost), a call the server ended (kick,
  removed channel, moved to another device, refused when joined again after
  a drop), a call the engine gave up with its reason, a move
  by a moderator or for being idle, a device that is missing, failed or was
  replaced, and a microphone that could not be sent. The words are the UI's.
  A `voice_disconnected` about another channel than the held call's is late
  and ignored, as in the current client.
- Nothing in the wiring starts media: the engine's task waits for
  directives, `SystemAudio` starts its device thread on the first device
  list or call, and libwebrtc starts with the first `Room::connect`.

## Voice UI (UI-11, UI-14; D-121, D-122)

- Joining: a voice channel's row in the sidebar joins it
  (`ServerShell::click_voice_channel`) when the session is connected and
  the call is not already in or joining that channel, as the current
  client's `voiceChannelClick.ts`; there are no tiles to open. A row of
  another voice channel switches: the call goes on until the server accepts
  the new channel (D-254). Leaving is the panel's red button.
- Roster (D-121): core sends `DeltaKind::VoiceRosterChanged` with the
  session's whole roster whenever a `voice_state`, `voice_leave`,
  `voice_roster` or `ready` changes it. The view model (`VoiceRoster`)
  lists participants under their channel in arrival order (people who
  arrive together by user id), named from the member list; an unknown
  member shows as "Unknown user". The member list's speaker icon reads
  the same tree.
- The view looks only at the newest roster of a batch, so the change also
  counts who came into each channel (`RosterCounts::joins_in`): one who is
  gone again by then is still heard as a join, and so is one who came while
  the connection was away. Who was there when the user joined does not count;
  who left since the token (`RosterDue::left`) and is listed again does. The
  channel the user is in keeps its own count, however many channels are joined.
- Rosters are kept per session in the view model: the tree lists the
  roster of the session it shows (none: nobody), and the call's moderation
  comes from the call's own session.
- Speaking rings: everyone the engine reports speaking in the held call, the
  user included, while it is connected.
- Panel (UI-11, `feat-chat` `views/voice.rs`, view model `VoiceCall`):
  shown above the user bar while a call is joining or held. Row 1 is the
  phase (Connecting…, Securing…, "Voice Connected",
  Reconnecting…, or the current client's failure line; Securing and
  Reconnecting in amber, as the current client) and the call timer (mm:ss,
  then hh:mm:ss, the current client's padded `formatDuration`), counted
  from the join click and kept across a rejoin of the same channel. Row 2
  is the call's channel name, from that session's channels whichever
  server is open, the Secured chip once the engine reports the call
  secured, the signal bars with the ping (a dash until the engine reports a
  round-trip time) and the switch of strong noise suppression. Row 3
  is camera, screen share (where a screen can be shared), music and leave;
  above it a bar while the user listens to somebody's music. The panel redraws only when what it shows changes;
  the timer ticks it once a second.
- Narrow layout (UI-10): below 900 px the panel's place is a strip in the
  bottom bar: a dot in the phase's colour, the channel, the lock, the timer
  and leave. The phase in words is its tooltip.
- People's icons (UI-56): the tree's rows carry one mark each, deafened
  before muted, red when a moderator did it.
- Ping (UI-58, `views/ping.rs`): its own view, so a measurement redraws only
  the bars. Quality is the worse of the round trip (100, 200, 400 ms) and the
  packet loss (1, 5, 10 %), as the current client.
- Password (UI-59, `views/voice_password.rs`): a refused join with the
  server's password codes opens the dialog instead of a message; Join sends
  the join again with the password, which is not kept anywhere. A join for
  another channel closes it.
- Volume menu (UI-57, `views/volume_menu.rs`, D-394): the slider and the mute
  go through `ChatActions` to the client, which saves them per server and
  tells the engine at once.
- Microphone settings (UI-60, `feat-settings` `microphone.rs`, D-391,
  D-392): the page holds a `MicMeter` while it shows.
- Notices (D-393, `owncord-app` `voice_notices.rs`): refused joins, ended and
  moved calls and device trouble as toasts, with the current client's words.
- User bar (UI-14): mic and deafen follow the current client's
  `VoiceCallbacks.ts`: deafening mutes too, undeafening unmutes unless the
  user had muted before, unmuting while deafened undeafens, and at most
  two presses a second act. Under a moderator's mute or deafen the button
  shows MicOff or HeadphoneOff, is disabled and says "You were muted by a
  moderator" or "You were deafened by a moderator". The state is per
  process and carries into and out of calls (D-59). The shell redraws for
  a call status change only when these buttons change.

## Interop test (D-58)

`tests/interop` (`owncord-interop-tests`, a dev crate) proves the pass mark
of the spike: an E2EE call between this client's real stack and the current
web client, each side decoding the other's audio, and a call that moves
between the two clients. It replaced the week-1 probe.

- **What runs.** `interop_peer` (`tests/interop/src/bin/interop_peer.rs`) is
  one client in one process: `TransportOptions` and a `PinStore`, the
  process-wide LiveKit clients registered through `register_livekit_clients`
  (the program stops when that returns `false`), sign-in, `Client` with an
  `AccountData` (so the client's own `set_identity` loads the identity key
  from an in-memory keychain and sets the call security, as the app does),
  `LiveKitEngine::start` over the client's `ServerMap` (as the app does,
  `Client::start_with_servers`), and a
  `SyntheticAudio` device. Nothing between the audio seam and the SFU is
  faked. It reads commands on stdin (`join`, `leave`, `report`, `quit`) and
  writes JSON lines; the engine's states, errors and peer trust are read by
  `observe`, which sits between engine and client and forwards every output.
- **Audio.** `SyntheticAudio` implements `AudioIo`: `captures()` is true,
  `attach_microphone` starts a task that hands the sink a 10 ms frame of a
  whole-Hz sine every 10 ms (muting stops it), and `add_peer` returns a
  `PeerFeed::tap` that a task drains every 10 ms into a per-user recorder
  (newest 10 s). A report measures the newest second per user: RMS, the
  strongest frequency from 100 Hz to 4 kHz (Goertzel, 5 Hz steps), and the
  share of power at the frequency the peer is expected to send. A pass needs
  the right frequency and a share above one half, so silence, a wrong key
  (the SDK delivers noise or silence, G-060) and a mixed-up peer all fail.
- **The web side.** `harness/interop.spec.ts` runs inside an OwnCord checkout
  at the pinned commit with OwnCord's own fullstack fixtures (server,
  LiveKit, users alice and bob, Chromium with a 660 Hz fake microphone).
  It measures the web client's live inbound tracks with a Web Audio
  analyser over 1.5 s: dominant frequency, level, and the share of the
  100 Hz to 4 kHz power within 15 Hz of the expected tone. A tone counts on
  three polls in a row with a share above one half, so noise from frames
  that did not decrypt does not pass. It also reads the page's E2EE
  counters (keys given to the E2EE worker, decode transforms installed,
  encryption never switched off) and fails on any E2EE, decrypt or key
  message in the console, except the two new-device notices that name the
  moving account in the call-move cases (G-361); the web-to-ours case also
  requires the other user's page to have logged one. Our tone is 440 Hz.
- **The peer side.** A report is judged only when its window holds at least
  24,000 samples, on three reports in a row (G-365), and needs RMS above 500,
  the right frequency (within 10 Hz), a power share above one half, audio
  within the last 1.5 s, at least one played encrypted track from that user
  and none refused as unencrypted. `expectPeerClean` then needs: no engine
  error, a secured connection, no refused track, every peer trusted
  (`Verified`, `FirstSight` or `NewDevice`, an allowlist), and no frame
  cryptor failure after the audio was established (after the move was seen,
  in the ours-to-web case). A cryptor failure earlier, while keys were
  moving, is not judged; the tone check is the decisive one (G-366).
- **Cases.**
  1. web alice holds the key, our bob joins: both hear the other's tone;
  2. our alice holds the key, web bob joins: the same;
  3. move web to ours: web alice and web bob are in the call, our alice
     joins; web alice leaves the call (her console says so, G-367), our alice holds
     the call, bob hears 440 Hz, our alice hears bob's 660 Hz (all checks of
     both sides above), and bob's page logged the new-device notice;
  4. move ours to web: our alice and web bob are in the call, web alice
     joins; our client reports `elsewhere_on_account` and the engine's
     `Disconnected(MovedToOtherDevice)`, stays out for 6 s and is clean
     after the move (`expectPeerClean` from the moment it saw the move);
     bob's 440 Hz track is gone, and web alice and web bob hear each other's
     660 Hz tone on the web side's checks;
  5. two of our clients over a self-signed server: REST, WebSocket and
     LiveKit signalling (`/livekit` on the server) all through the pinned
     certificate; both sides pass the peer-side checks.
  6. web alice shows her camera (VP8 and VP9), our bob watches it as a tile,
     closes and opens it; the tile gets pictures in its size, and waits when
     the camera goes off;
  7. our bob shows a camera (VP8 and VP9) that is red and blue in turn, off
     and on again: web alice's tile shows both colours each time, in the
     format chosen, and is gone when the camera is off.
  LiveKit's media address: the fixture's is loopback, which libwebrtc on
  Windows cannot send to, so the spec swaps in the machine's own IPv4 address
  there (`OWNCORD_INTEROP_RTC_IP`; Linux keeps loopback, G-368).
  A failed case prints the peers' logs (the peer always logs to stderr), the server log and the web consoles.
  Every started peer is stopped after its test (quit, then killed after 8 s).
  A CI run that lacks the peer or the LiveKit binary fails; a local one skips.
- **Running it.** `cargo build --release -p owncord-interop-tests --bin
  interop_peer`, then `tests/interop/harness/run.sh <owncord-checkout>
  target/release/interop_peer`. The checkout must be at the commit in
  `crates/owncord-proto/schema/OWNCORD_COMMIT` (the e2e support files differ
  between OwnCord commits; `git archive <commit> | tar -x -C <dir>` gives a
  clean tree) and needs Go, Node 26 and, for the browser,
  `OWNCORD_INTEROP_CHROMIUM` or Playwright's own download. The script builds
  the server, installs the pinned `livekit-server`, builds the web bundle and
  runs Playwright. Plain `cargo test` runs the unit tests of the tone
  analysis, the synthetic device, the observer and the server map; the
  end-to-end run needs a server and is the workflow's job
  (`.github/workflows/interop.yml`: Linux and Windows at the pin on
  path-filtered PRs and nightly, Linux at OwnCord `dev` head nightly and on
  demand).
- **Video.** The web client turns its camera on in VP8 and in VP9; the peer
  opens a 320x180 view (`watch`), which must get changing pictures of that
  size, and wait again when the camera goes off.
- **Not covered.** Screen share and H.264 (Playwright's Chromium cannot
  encode it); the web room's own view of a
  remote publication's encryption type (the page does not expose its room;
  the E2EE worker counters stand in); the cpal device path (the unit
  tests of `audio/` and the `SystemAudio` measurements cover it); a wrong
  key on purpose (the probe's negative control used a flag the real stack
  does not have); more than three participants.
