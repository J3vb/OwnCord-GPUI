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
  start path after `auth_ok`. Until it is loaded, `join_voice` answers
  `VoiceNotReady`.
- Peer pins live in `<data>/identity_pins.json`, one text entry per
  `{host}:{userId}` in the current client's format (so they can be imported,
  O-03). The client keeps them in memory and writes behind; the engine sees
  them through `PinBook` (never blocking).
- A peer is `Verified` (pinned key, good signature), `FirstSight` (new peer,
  pinned now), `NewDevice` (new key of a pinned peer, pinned unacknowledged and
  surfaced) or `Unverified` (bad signature, past five keys, or the pin store
  failed). No key is exchanged with an unverified peer (E2E-5).

## Offers (D-50)

Offers are opened only from a `VerifiedPeer` (made by a verified announce)
and only in at least the layout the peer announced it reads: a peer that
announced `bound_offers` must send v3. The per-peer epoch rollback check is
the engine's, as it needs state.
