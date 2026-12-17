# Voice engine: design notes (phase 1 lane A)

How the pieces of an encrypted call fit, for review of the voice PRs
(architecture sections 7.4 and 9). Update this file in the PR that changes
any of it.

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
  (`AccountKind::Identity`, KEY-6), created on first use, loaded off the
  start path after `auth_ok`. Until it is set, `join_voice` answers
  `VoiceNotReady`.
- `set_voice_security` parses the key and refuses it (`VoiceIdentity`) when it
  does not parse, is not the key the session sent in `auth`, or is for another
  user. Security set before `auth_ok` named the user is dropped if the user
  differs. A token that arrives with no security set is left at once
  (`voice_leave`), never held.
- The key is stored as base64 PKCS#8. A stored key that does not parse is
  left untouched and voice stays off for that account: replacing it would
  show this device to every peer as a new device. Forget removes it;
  sign-out keeps it.
- `ClientHandle::connect` loads the key in its own task when the session
  has an account and the app has set the peer pin store
  (`set_peer_pins`); the session connects meanwhile. Loads run one at a
  time, so two sessions racing on a first sign-in agree on one key.
- Peer pins live in `<data>/identity_pins.json`, a versioned document whose
  `peers` map holds one pin set text per `{host}:{userId}` (the host as its
  server key, `owncord_parse::pins::identity_pin_key`), the same text the
  current client stores, so its pins can be imported (O-03). The import must
  merge the current client's legacy key spellings onto this key, and match
  an IDN host by its punycode form, or those pins are lost. The client
  keeps them in memory and one task writes them behind through the persist
  writer, waiting for the disk so a failed write is counted (G-201). The
  app calls `PeerPinStore::flush` before it stops the writer, so a pin made
  just before exit is kept. The engine sees them through `PinBook` (never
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

- `owncord_voice::e2ee::E2eeMachine` is a port of the current client's key
  exchange with no LiveKit, no async and no clock: the engine passes each
  `Input` with the current instant, carries out the returned `Action`s in
  order (`Send` a frame, `SetKey` / `SendWith` a slot, `ClearKeys`,
  `Secured`, `Peer`, `Refused`, `Failed`) and sends `Input::Tick` at
  `next_deadline()`.
- `JoinStarted` makes a new ephemeral key and resets every per-call state;
  nothing received before it or after `Ended` is kept. A holder makes the
  room key and announces; a member announces and waits 10 s, announces once
  more and waits 5 s, then fails closed.
- The role is the lowest id of the roster, the verified announcers and this
  user (an announce can arrive before its sender's state). A full roster
  (`Roster`, `Resync`) is needed before the machine promotes itself; an
  offer from a lower id also stands a holder down. A new holder, and a
  holder whose keyed peer left, rotates. A snapshot drops every announcer
  and keyed peer not in it.
- Announces are checked with `owncord-crypto` and the `PinBook` (compare
  and swap, three tries). Only `Verified`, `FirstSight` and `NewDevice`
  peers keep a key; any other result drops the peer's key at once, which
  counts as that peer leaving (its key retired, a holder rotates).
  `PinsChanged` checks the peer's latest announce again. A key a peer
  moved off, or that left with it, is retired against replay.
- Offers: layout by the peer's capabilities, v3 required from a peer that
  announced `bound_offers`, a per-peer epoch mark (equal allowed, reset by
  a new ephemeral key). Outgoing offers queue one per peer and are wrapped
  when the pacing budget allows, so a queued offer always carries the
  current key or is dropped.
- `Resumed` announces again; a holder offers every peer again, a member
  announces once more if no offer confirms its key within 5 s.
- Bounds: 200 peers (roster, announces, keys, queue), 1,024 retired keys,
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
  go to the `AudioIo` seam (`owncord_voice::audio`); `NoAudio`, the only
  implementation so far, lists no device and publishes no track.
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
  call (G-021). The send slot is set on this participant's own frame
  cryptors, again for each track published later (G-057).
- Fail closed (E2E-5): the room is joined only after `Secured`, with every
  key the call holds; keys that changed while the join ran are put in
  again before `Connected { secured: true }`. A key the SDK refuses, or a
  machine `Failed`, ends the call: `Error(E2ee(..))`, then
  `Disconnected(ConnectionLost)`.
- Rooms: one per join, behind the crate's `RoomConnector`/`MediaRoom`
  traits (the LiveKit one in `room/livekit.rs`, a scripted one in the
  tests). Joins (bounded at 20 s) and closes (2 s) run as futures in the
  task's `JoinSet`, so directives keep flowing meanwhile. Each join has a
  cancellation token (a child of the engine's stop token) that ending the
  call fires, so a new call or `close` never waits for a hung join. A
  join given up or timed out drops the SDK's connect, whose room the SDK
  closes in a task of its own with no bound; the join stays counted for
  2 s after that, which usually covers that close, or 250 ms when the
  engine is stopping (G-214). A new room is joined only when every
  earlier room of this client is closed or counted out that way,
  including one whose join finished after its call ended: two rooms with
  one identity would drop each other (G-213).
- Media reconnect (section 9.2; the engine only ever holds a call held
  here): the SDK's own reconnects show as `Reconnecting` and `Connected`.
  A lost room is closed and joined again with the latest token, up to
  three times (after 1, 2 and 4 s); when the third rejoin fails too, the
  call ends with `Error(Connect)`. A first join that fails is retried the
  same way. The count of failures starts again only after a room stayed up
  for 30 s, so a room that drops right after each join still ends the
  call.
  A removal by the media server (another join with this identity, removed,
  room deleted or closed) ends it with `Disconnected(RemovedByServer)` and
  no rejoin.
- `close` stops the task: the machine ends (keys wiped), a running join
  is cancelled, the room is closed, and every join and close still running
  is awaited side by side (about 2 s at most, inside the 3 s shutdown
  budget of section 3.6); a room that finishes joining then is closed at
  once. A room stays with the engine until its close has finished, so a
  close cut short (the task unwound with it in flight) starts again on
  the runtime. Dropping the engine stops the task the same way without waiting
  for it. A joined room that is dropped without being closed (the task
  panicked) starts its own close on the runtime.
- Send slot on new tracks: livekit 0.13 makes a track's sender cryptor
  inside `publish_track`, starting at key index 0 (G-057). The room sets
  the send slot on every own cryptor on `LocalTrackPublished`, which
  reaches it after `publish_track` returned. The audio path that publishes
  the microphone must therefore call the room's send-slot update right
  after `publish_track` returns and only then start feeding frames into
  the source, so no frame is encrypted with the slot-0 key while the
  call sends with slot 1.
- libwebrtc starts with the first `Room::connect`; building the engine and
  `devices` never touch it.
