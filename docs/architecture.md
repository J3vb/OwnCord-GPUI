# OwnCord native desktop client: architecture

Status: baseline revised 2026-12-16 after the architecture and concurrency
reviews; the full build is under way. Changes go through a PR that edits this
file and adds a decision to section 15.

This client is written in Rust with GPUI for Windows and Linux. It is planned to
become the OwnCord desktop client, with the same features as the current
desktop client except the items listed as non-goals. The spike in
`docs/spike-plan.md` is phase 1 of the roadmap in section 14; its UI may be
thrown away, its core may not.

This document is self-contained: requirement IDs (`TLS-1`, `KEY-5`, ...) are
defined in section 7, budget IDs (`B1`..`B13`) in section 1. Two companion
files are created in phase 0 and kept current from then on: `docs/parity.md`
(every feature of the current desktop client and its status here) and
`docs/gotchas.md` (every problem hit, section 16). The wire protocol reference
is OwnCord's `docs/protocol.md` and `docs/api.md` at the pinned commit
(section 5).

---

## 1. Goals, non-goals, quality bar

### Goals

1. Full feature parity with the current OwnCord desktop client, on Windows
   10/11 x64 and Linux x64 (Wayland and X11), aarch64 later.
2. Clearly lower memory, faster start, smoother scrolling and lower idle CPU
   than the current client on the same machine (budgets below).
3. Security equal to or stricter than the current client in every area; secrets
   never leave the Rust process and never reach a UI string, a log or disk in
   plain text.
4. Wire-compatible with OwnCord servers of the same protocol epoch, and
   interoperable with the current client in voice E2EE calls, including the
   same user on both clients at once.
5. A structure a team can extend for years: strict layers, one owner per
   concern, typed boundaries, generated protocol constants, and tests at the
   lowest layer that can catch a defect.
6. Prefer maintained libraries over hand-written code; where we write our own,
   section 15 records why.

### Non-goals (decided)

- Screen reader support. We write no AccessKit code. GPUI compiles AccessKit in
  and we leave it at its defaults. Keyboard reachability, reduced motion, font
  scale and contrast options are kept: they are not screen-reader work.
- Android-only features (push, metered network, share-in, phone UI) and the
  browser client layer.
- macOS (no target, no CI). Code stays portable where it costs nothing.
- The admin panel: it stays server-rendered and opens in the browser, as today.
  Inline moderation and management features are in scope.
- Embedded web content, but for one thing: YouTube's own player, on Windows
  (D-455, D-456).

### Quality bar

- Zero known defects at merge; no new hidden debt. Every `#[allow]`/`#[expect]`,
  TODO or quarantined test carries a tracking id (section 12).
- No panics in production code paths (`unwrap_used`, `expect_used`, `panic`,
  `todo`, `unimplemented`, `dbg_macro` denied); parsers also deny
  `indexing_slicing` and `arithmetic_side_effects`.
- `unsafe_code = "forbid"` everywhere except `owncord-platform` (section 2).
- Budgets (gating on mid-tier reference hardware: 4C/8T laptop, 16 GB,
  integrated GPU, 1080p 60 Hz). The table below holds them; changing a number
  is a reviewed PR with before and after data. CI gates the scroll budget
  (`.github/workflows/perf.yml`), and `scripts/measure.sh` and `measure.ps1`
  measure a release build.

| ID | Budget | Target | Hard fail |
| --- | --- | --- | --- |
| B1 | Warm cold-start to usable channel list | <= 500 ms | > 800 ms |
| B1c | First frame (skeleton UI) | <= 150 ms | > 300 ms |
| B2 | Idle RSS, 1 server, 10 min | <= 150 MB | > 220 MB |
| B3 | Idle RSS, 5 live servers | <= 260 MB, <= 20 MB per extra server | > 400 MB |
| B4 | 10k-message channel with 1,000 images | <= base + 120 MB, back to base + 40 MB within 30 s of leaving | > base + 250 MB |
| B5 | Scroll frame time, 10k list, fling | p99 <= 12 ms, no frame > 33 ms | p99 > 16 ms |
| B6 | Key to glyph latency | p99 <= 25 ms | > 50 ms |
| B7 | Idle CPU, focused, nothing changing | 0 frames drawn (except caret blink) | any continuous redraw |
| B8 | Client-added voice latency | <= 60 ms | > 100 ms |
| B9 | Video frame decode-done to GPU submit (1080p) | <= 2 ms CPU; 0 allocations per frame on path A (section 9.6) | > 4 ms |
| B10 | 9 tiles x 30 fps | <= 25% of one core | > 50% |
| B11 | Reconnect to usable after a 5 s drop | <= 3 s | > 8 s |
| B12 | Installed size | <= 110 MB (D-368) | > 130 MB |
| B13 | UI cost of applying a batch of <= 100 events | <= 1 ms | > 4 ms |

CI gates relative regressions and deterministic counters only (instruction
counts, allocation bytes, frames drawn while idle); CI runners render with
software Vulkan, so absolute frame timings are measured per release on the
reference machines.

---

## 2. System context and crate layout

### 2.1 System context

```mermaid
flowchart LR
  user([User])
  subgraph Desktop["Desktop process: owncord-native"]
    app["app/ (GPUI): shell, features, view models"]
    client["owncord-client: orchestration facade"]
    core["owncord-core: session, API, state, outbox"]
    vapi["owncord-voice-api: VoiceEngine trait + types"]
    voice["owncord-voice: LiveKit room, audio, video, E2EE"]
    transport["owncord-transport: every network connection"]
    desktop["owncord-desktop: safe OS-feature logic"]
    platform["owncord-platform: OS calls, all unsafe"]
    persist["owncord-persist: files"]
    app --> client
    app -. "wires real engine" .-> voice
    client --> core
    client --> vapi
    voice --> vapi
    core --> transport
    voice --> transport
    client --> desktop
    desktop --> platform
    client --> persist
  end
  server[("OwnCord server\nREST + WebSocket")]
  sfu[("LiveKit SFU via\nserver /livekit path")]
  ext[("External sites\n(opt-in previews)")]
  gh[("GitHub Releases\n(update manifest)")]
  os[("OS: keychain, tray,\nnotifications, portals,\naudio devices, GPU")]
  user --> app
  transport -- "TLS, TOFU-pinned" --> server
  transport -- "signal WSS, pinned" --> sfu
  voice -- "DTLS-SRTP media, E2EE frames" --> sfu
  transport -- "web PKI, no token" --> ext
  transport -- "web PKI, signed manifest" --> gh
  platform --> os
  app -- "window, input, GPU" --> os
```

Trust boundaries: every byte from the server, peers, external sites and the
update host is untrusted input for parsing, size and rendering. The GPUI layer
never sees wire JSON, raw URLs from content, secrets or network-supplied paths;
it receives typed, validated, bounded values (rule B-1).

### 2.2 Repository layout

```
Cargo.toml                 workspace, [workspace.dependencies] with exact pins
rust-toolchain.toml        pinned toolchain (the app's toolchain)
deny.toml  clippy.toml  .config/nextest.toml
crates/                    no crate here depends on GPUI
  owncord-proto/           L0  wire types: generated constants + payload shapes + fixtures
  owncord-text/            L0  message markup parser -> RichText AST, link and unicode policy
  owncord-crypto/          L0  voice E2EE primitives, identity pins, safety numbers, sealing
  owncord-voice-api/       L1  VoiceEngine trait, VoiceDirective/VoiceInbound/VoiceOutput, VoiceOwner
  owncord-transport/       L1  the only crate that opens network connections
  owncord-persist/         L1  atomic files, versioned documents, paths
  owncord-platform/        L1  thin OS adapters: the only crate with unsafe and OS API crates
  owncord-desktop/         L2  safe logic over platform adapters (activity, PTT, tray model, ...)
  owncord-core/            L2  session engine, REST API, domain state, outbox, subscriptions
  owncord-voice/           L2  implements VoiceEngine: LiveKit room, audio, video mailbox, E2EE
  owncord-client/          L3  facade: server sessions, settings store, voice orchestration, images
  owncord-testutil/        dev helpers (must!, temp dirs, paused time, fixture loader)
  owncord-testserver/      dev: scripted fake server
  owncord-realserver-tests/ dev: scenarios against the real server at the pinned commit
  owncord-bench/           dev: fixtures and benchmarks (10k messages, images, video)
app/                       GPUI and gpui-kit live only here
  owncord-bridge/          L4  tokio runtime global, spawn bridge, event pump, mailbox
  owncord-viewmodel/       L4  GPUI entities per domain, fed by deltas; Navigator/VisiblePanes
  owncord-ui/              L4  gpui-kit facade, theme, i18n, shared components
  owncord-services/        L4  what every feature shares and that fetches or saves (D-449)
  features/feat-*/         L5  one crate per feature area, owns its screens
  owncord-app/             L6  binary: shell, composition, OS integration, real voice engine
xtask/                     repo checks (deps, unsafe, egress, clippy config, patches)
fuzz/                      cargo-fuzz targets (own lockfile, excluded from workspace; markup's are in crates/owncord-text/fuzz)
tests/interop/             dev: voice interop test (real client stack + synthetic audio device vs the current web client)
patches/                   patched third-party crates, only when unavoidable (section 9.8)
scripts/                   update-protocol.sh, webrtc-toolchain.sh, realserver.sh, measure.sh and .ps1
docs/                      this file, parity.md, gotchas, decisions, design, spike plan and results
```

Feature crates today: `feat-connect` (sign-in, servers, certificate prompts),
`feat-chat` (channel tree, messages, composer, and the DMs, threads, members,
search and viewer screens), `feat-voice-ui` (the call surface and its video),
`feat-settings`, `feat-profiles` (the profile card, the note on it and the
menu of a person) and `feat-moderation` (reporting to the moderators). A new
area gets its own crate when it grows too large for one of these.

### 2.3 Crate responsibilities

| Crate | Owns | Never does |
| --- | --- | --- |
| `owncord-proto` | `PROTOCOL_EPOCH`, `ClientMsgType`/`ServerMsgType`, enums and error codes generated from OwnCord's `protocol/schema.json`; id newtypes (`UserId`, `ChannelId`, `MessageId`, ...); payload structs (hand-written, fixture-tested); `Envelope` with a borrowed raw payload; vendored fixtures | I/O, async, logging of payloads |
| `owncord-text` | Markup tokenizer and parser to `RichText` (flat runs + small block list), mentions, custom emoji tokens, timestamps, link classification (scheme allowlist, punycode display), bidi/zero-width/combining-mark sanitising, file-name sanitising, deep-link grammar | Rendering, network, backtracking regexes on user text |
| `owncord-crypto` | ECDSA P-256 identity (P1363 signatures), ECDH P-256 with a reusable per-join private key, HKDF, AES-256-GCM offer wrap v1..v3, safety numbers, identity pin sets (via `owncord-parse`), sealing of local files, `Secret<T>` re-exports | Network, keychain access, LiveKit types |
| `owncord-voice-api` | `trait VoiceEngine`, `VoiceDirective`, `VoiceInbound`, `VoiceOutput`, `VoiceOwner`, `CallOwnership`, device and stats value types; a `FakeVoiceEngine` behind a `test-support` feature | Any implementation |
| `owncord-transport` | `ServerAddr`; rustls `CryptoProvider` install; TOFU `PinVerifier` and in-memory pin map; `PendingCert`; the connection factory (`Transport`): REST client with byte caps, split WS reader/writer, file download/upload streams, image fetch with origin checks, the process-global LiveKit WS/HTTP clients; the external-content broker client; the update-manifest client | Domain logic, UI, disk writes (pin persistence goes through an injected sink) |
| `owncord-persist` | Data/cache/log directories (`directories`), atomic writes (`tempfile` + fsync + rename + dir fsync), versioned JSON documents with migrations, a sealed outbox/drafts file, a writer task with its own stop message, size-capped blob cache | Knowing what the data means, network |
| `owncord-platform` | Thin adapters, the only crate allowed `unsafe` and OS API crates: keychain store, owner-only file permissions, single-instance lock and IPC (`interprocess`), deep-link registration, autostart entries, tray (`tray-icon`), global keys, idle time, cameras, screen and app sound capture, graphics card list, notifications, taskbar badge and attention, window requests, region format, Mark-of-the-Web, facts about this process and where the app is installed, YouTube's player in a web view (D-456). Planned: sealed-file key storage, process hardening, native crash records, media-session enumeration, realtime thread limits | Policy or domain logic; each adapter is a small trait implementation per OS |
| `owncord-desktop` | Safe logic over the platform adapters: game and media activity detection rules, push-to-talk state machine, tray menu model, unread badge model, autostart entry content, window preferences, notification text building and escaping, crash log formatting, external-open URL policy | `unsafe`, OS API crates, network |
| `owncord-core` | Per-server `ServerSession`: connection state machine (auth, resume, replay, gap detection, liveness, backoff), typed REST API (batching, rate limiting), domain state and reducers producing `Delta`s, subscriptions and staleness, focus and read derivation from `VisiblePanes`, outbox, history windows, permissions, capabilities, server clock | GPUI, LiveKit, audio devices, OS calls |
| `owncord-voice` | `VoiceEngine` implementation: LiveKit `Room` per join attempt, E2EE key-holder state machine and key provider glue, audio capture (cpal, APM, RNNoise) and playout mixer, camera and screen capture, app-audio share, remote video into latest-frame mailboxes, stats | Server WebSocket, UI |
| `owncord-client` | `Client` facade: session registry keyed by `SessionId`, profile store, sign-in flows, secrets (via platform), `SettingsStore` (authoritative settings), consent and streamer-mode gates, voice orchestration and call ownership, `Uploads` (files of unsent messages), `ImageStore` (fetch via transport, decode under limits, caches), notification policy, update checker; exposes `ClientHandle` commands and `ClientEvents`; `SlowAccount` and `FakeSignIn` behind a `test-support` feature | GPUI, LiveKit (it only knows `dyn VoiceEngine`) |
| `owncord-bridge` | The tokio `Runtime` as a GPUI `Global` (`Option<Runtime>`), `spawn_tokio` returning GPUI tasks that abort on drop, the event pump and the coalescing mailbox, shutdown sequencing | Domain logic |
| `owncord-viewmodel` | GPUI `Entity` per domain slice (section 4.7), applying `Delta`s; presentation-derived data per window (day dividers, author grouping, block filtering); `Navigator` and `VisiblePanes` | Widgets, layout |
| `owncord-ui` | The only importer of `gpui-kit`; component facade, theme tokens and themes, i18n catalogs and `Text`, icons, overlay host, shared composite components (message list, rich text element, composer editor, avatar, member row), keymap and action registry | Talking to `owncord-client` commands (it renders view models and emits actions) |
| `owncord-services` | The GPUI globals every feature shares: `Pictures`, `Downloads`, `Clips`, the uploads desk and the consent for other sites' content (D-449) | Screens; business rules |
| `feat-*` | Screens and flows of one area: views, actions, route registrations | Depending on another `feat-*` crate, on `gpui-kit` directly, or on any `crates/` crate except through `owncord-client` re-exports |
| `owncord-app` | `main`, process setup (single-instance check first, hardening, crash hooks, provider install, tracing, runtime), window, shell layout, destination table, `PlatformEvent` dispatch (tray, hotkey, deep links, notification clicks) through `owncord-client::platform`, constructs the real `owncord-voice` engine and hands it to the client | Feature logic |

### 2.4 Dependency rules (CI-enforced)

Allowed direct dependencies between workspace crates. Anything not listed is
refused. `client (types)` means re-exported types and `ClientHandle` only.

| Crate | May depend on |
| --- | --- |
| `owncord-proto` | none |
| `owncord-text` | proto |
| `owncord-crypto` | proto |
| `owncord-voice-api` | proto |
| `owncord-transport` | proto |
| `owncord-persist` | platform |
| `owncord-platform` | proto |
| `owncord-desktop` | proto, text, platform |
| `owncord-core` | proto, text, crypto, transport, persist |
| `owncord-voice` | proto, crypto, voice-api, transport, platform |
| `owncord-client` | proto, text, crypto, voice-api, transport, persist, platform, desktop, core |
| `owncord-bridge` | none |
| `owncord-viewmodel` | text, client (types), bridge |
| `owncord-ui` | text, client (types), bridge, viewmodel |
| `owncord-services` | client (types), bridge, viewmodel, ui |
| `feat-*` | client (types), bridge, viewmodel, ui, services |
| `owncord-app` | client, voice, bridge, viewmodel, ui, services, every `feat-*` |
| dev crates | anything below them, `dev-dependencies` only |

Only `owncord-app` depends on `owncord-voice`, so libwebrtc is linked into the
app binary, the voice crate's own tests and the interop test program
(`owncord-interop-tests`, a dev crate under `tests/interop`, D-58), and nowhere
else. Every client, view model, UI and feature test uses `FakeVoiceEngine`.

Allowed direct third-party dependencies for the distinctive crates (only the
listed workspace crates may name them):

| Third-party crate | Only in |
| --- | --- |
| `gpui`, `gpui_platform` (same exact version as `gpui-kit` pins) | `owncord-bridge`, `owncord-viewmodel`, `owncord-ui`, `feat-*`, `owncord-app` |
| `gpui-kit`, `gpui-component`, `gpui-base` | `owncord-ui` |
| `reqwest`, `tokio-tungstenite`, `hyper*`, `rustls`, `rustls-platform-verifier`, `webpki-roots`, `livekit-net`, `html5ever`, `markup5ever` (D-159) | `owncord-transport` |
| `livekit`, `libwebrtc`, `cpal`, `nnnoiseless` | `owncord-voice` |
| `rtrb` | `owncord-voice`, `owncord-client` (long sound clips, D-494) |
| `tempfile`, `directories` | `owncord-persist` |
| `rusty-leveldb`, `rusqlite` | `owncord-persist` (reading the current client's webview storage for the import, D-183) |
| `keyring-core` and store crates, `tray-icon`, `ksni`, `global-hotkey`, `ashpd`, `zbus`, `interprocess`, `windows`, `webview2-com` (YouTube's player, D-456), `libc`, `nix` | `owncord-platform` |
| `image` and format decoder crates, `quick_cache` | `owncord-client` |
| `minisign-verify`, `semver` (D-362) | `owncord-client` |
| `aws-lc-rs` | `owncord-transport`, `owncord-crypto` |

Enforcement:

1. `cargo xtask check-deps` reads `cargo metadata`, takes the direct
   dependencies of each workspace member and fails on any edge outside the two
   tables (the tables are data in `xtask/layers.toml`, kept equal to this
   section). It also fails unless `cargo tree -i gpui` resolves exactly one
   version, equal to the version `gpui-kit` pins.
2. `cargo xtask check-egress` fails if `reqwest::Client`, `ClientBuilder`,
   `connect_async`, `TcpStream::connect`, `UdpSocket::bind`,
   `rustls::ClientConfig` or `Room::connect` appears outside
   `owncord-transport` and the voice room module (TLS-1); if a web view is used
   outside `owncord-platform::player`, or that is opened outside the app's
   `youtube.rs` (D-456); and if an `img()`
   call receives anything other than an `ImageStore` handle or a bundled asset
   (IMG-7).
3. `cargo xtask check-unsafe`: `unsafe` only in `owncord-platform`, which uses
   `#![deny(unsafe_op_in_unsafe_fn)]`, clippy `undocumented_unsafe_blocks` and
   `multiple_unsafe_ops_per_block`, and a `// SAFETY:` comment per block. All
   other crates inherit `unsafe_code = "forbid"`.
4. `deny.toml` bans globally: `openssl`, `openssl-sys`, `native-tls`, `git2`,
   `gtk` and `gtk-sys`; `ring`, as the rustls feature and as a crate; LiveKit's `rustls-tls-*` and `native-tls*`
   features; wildcard versions; unknown registries; git sources other than the
   pinned OwnCord repository.
5. `clippy.toml` `disallowed-methods`: `tokio::sync::mpsc::unbounded_channel`,
   `std::sync::mpsc::channel`, `futures::channel::mpsc::unbounded`,
   `Runtime::block_on`, `std::thread::sleep`, `image::load_from_memory*`,
   `image::ImageReader::with_guessed_format`, `gpui::App::set_http_client`;
   plus `std::fs::*` in `app/` crates. Exceptions use
   `#[expect(..., reason = "...")]` with a tracking id.
6. `cargo xtask check-limits`: the length of files and functions, and how
   branched a function may be. Older code over a limit is on a list that only
   shrinks (D-550).
7. Everything under `crates/` except `owncord-voice` builds and tests without
   GPUI system libraries, without libwebrtc and without a GPU.

---

## 3. Runtime and threading model

### 3.1 Threads

| Thread(s) | Runs | Rules |
| --- | --- | --- |
| GPUI main thread (foreground executor) | Input, layout, paint, entity updates, `cx.spawn` tasks | Never blocks; no `block_on`, no file or DNS I/O, no wire parsing, no markup parsing. One named exception: the Windows session-end handler (section 3.6) |
| GPUI background executor | Small CPU jobs started from the UI (local fuzzy search) | `Send` futures only; never tokio I/O |
| tokio multi-thread runtime, `worker_threads = min(4, cores)`, `max_blocking_threads = 32`, named `oc-rt-*` | Network tasks, sessions, reducers, REST, image fetch, voice signalling and E2EE | Never touches a GPUI type |
| tokio blocking pool | file writer, keychain calls (with timeouts), image decode (semaphore `min(cores/2, 4)`) | Each use has a concurrency cap and a timeout |
| Video thread (one per process, `oc-video`) | I420 scale and convert for path B (section 9.6) | Never shares a lock with the UI |
| libwebrtc threads | Media encode/decode, network | Owned by the SDK |
| Audio callbacks (cpal) | Capture and playout | No locks shared with UI, no allocation, wait-free SPSC rings (`rtrb`), fixed-size buffers |

### 3.2 The bridge (`owncord-bridge`)

GPUI executors are not tokio; a tokio-reactor future polled on a GPUI executor
panics or never wakes (`docs/gotchas.md`). The bridge is ours (no published
crate supports gpui 0.3) and is small and heavily tested.

- `Tokio::init(cx, runtime)`: stores `Option<Runtime>` in a GPUI `Global`. The
  runtime is built in `main` before GPUI starts.
- `spawn_tokio(cx, fut) -> gpui::Task<Result<T, Cancelled>>`: spawns on tokio,
  awaits the `JoinHandle` on the GPUI background executor, aborts the tokio
  task when the GPUI `Task` is dropped.
- `EventPump`: one per client. The tokio side writes into a coalescing
  `DeltaAccumulator` (section 4.4) and sets a wake flag; the foreground loop
  awaits the wake, swaps the accumulator out in O(1), applies it to entities
  and notifies only changed entities. The reducer never waits on the UI: the
  accumulator never blocks a producer. Per-turn work is capped (2 ms or 2,000
  deltas) and is split **only at source-event boundaries**, so a `ready` diff
  is never half-applied. Bursty sources are rate-floored to one apply per 8 ms.
- `Mailbox<K, V>`: a slot map for **media-rate signals only** (video frames,
  audio levels, voice stats). Protocol: the producer stores the value, then
  sets the dirty flag, then wakes a foreground task that notifies the owning
  entity; the consumer clears the flag, then takes the value. This order never
  loses the last value of a burst. Model-checked with `loom`. Nothing that
  comes from the server rides a mailbox.
- Commands go the other way as methods on `ClientHandle` that do a bounded
  `try_send` and return `Result<RequestId, Busy>` at once; the UI shows a busy
  state instead of queueing without bound.

### 3.3 Channels and backpressure

Every queue has a capacity, a full policy and a drop counter. No unbounded
queue for anything fed by the network, a device or a peer.

| Flow | Queue | Full policy |
| --- | --- | --- |
| WS reader -> session reducer (per attempt) | bounded 1024 frames and 96 MiB, `try_send` | Never wait: the attempt is ended deliberately and resumed from the applied watermark (section 4.5); counted |
| Session writer (per attempt) | bounded 256 | Caller gets `Busy`; each write has a 10 s timeout |
| Reducer -> UI | `DeltaAccumulator` (merge table, section 4.4) | Never blocks; per-window overflow becomes a `WindowSnapshot` delta carrying rows |
| UI -> client commands | bounded 256 | `Busy` to the caller |
| `VisiblePanes`, settings key groups | `tokio::sync::watch` | Latest value wins |
| Outbound chat sends | outbox (section 4.6) + ported rate limiter | Send disabled with cooldown |
| Core -> voice orchestration (`VoiceInbound`) and voice -> core (`VoiceOutput` frames) | bounded 256 each, ordered, lossless | On full: roster changes are rebuilt from a roster snapshot (`VoiceInbound::Resync`); signals a roster cannot carry (token, ready, resumed, moved, disconnected, join failed) wait in order for room (up to 16); past that they are dropped and the resync says so (`lost`), and the orchestrator ends a held call the roster no longer lists (9.2) and gives up an outstanding join with `voice_leave`; never dropped silently |
| Audio capture -> encoder, decode -> playout | SPSC ring, <= 200 ms | Drop oldest back to prime |
| Video decode -> UI | one-slot mailbox per track subscription | Overwrite, count `frames_dropped_late` |
| Image fetch/decode | work queue 256 with cancellation by visibility epoch | Drop lowest priority |
| Logs | `tracing-appender` non-blocking, lossy | Drop with counter |

### 3.4 Cancellation and ownership

- Every long-lived task is owned: by a `JoinSet` inside the struct that
  started it, or by a GPUI `Task` stored in the entity that started it.
  Dropping the owner cancels the task. No detached `tokio::spawn` (review rule).
- Identities, from widest to narrowest:
  - `SessionId`: one per sign-in to a (server, account), a process-wide
    generation counter. Every `Delta`, request result, mailbox key and
    `VoiceOutput` carries it; the UI and the client router drop anything whose
    `SessionId` is not live.
  - `AttemptId`: one per connection attempt within a session. Terminal outcomes
    (`SESSION_REPLACED`, auth failure) count only when they arrive on the
    current attempt. The old attempt's reader and writer are joined before the
    next dial, so attempts never overlap.
  - `JoinAttempt`: one per voice join within a session (section 9.2).
- Each session owns a `CancellationToken` (child of the client token); each
  attempt owns a child token. Work from an older attempt or session checks its
  identity before writing shared state.
- `select!` arms are cancel-safe; a `send` of a frame or a delta is never a
  `select!` arm. No lock is held across `.await` (`clippy::await_holding_lock`
  denied).

### 3.5 Session teardown (sign-out, server switch, forget server)

Teardown is ordered and the first step is synchronous:

1. **Gate (synchronous).** Cancel the session token and close the session's
   routing gate in the client: from this instant nothing more flows from core
   to voice or to the UI for this `SessionId`, whatever tasks are still alive.
   The session leaves the registry, its profile's barrier is set and the
   teardown is counted as running in the same critical section, so no new
   session of the profile starts until the UI acknowledged step 5, and
   process shutdown always finds either the session or its teardown. Steps
   2-5 then run as a task of their own, so a caller that stops waiting never
   leaves the barrier without its delta.
2. **Voice (bounded 2 s).** If the call is held here, or a join was still
   outstanding, send `voice_leave` over the still-open socket, then leave the
   room and unpublish. If the socket is already down, or the frame is not
   written in time, set `leave_owed` for the profile (section 4.5) and leave
   the room locally. The client keeps it until it quits; a quit leaves the
   channel to the server's own grace window.
3. **Session (bounded 2 s).** Graceful WS close through the writer. Then abort
   and **join** every task of the session before continuing.
4. **Cache** (sign-out and forget only): delete caches, keychain entries and
   outbox for that (server, account), then call the logout endpoint
   (`POST /api/v1/auth/logout`, bounded 2 s) when signing out, so quitting
   during the call leaves no local data behind. A removal still waiting on
   the keychain after 1 s no longer holds the call back. Sign-out removes the token,
   remembered password and outbox key entries and the account's data and
   cache directories, and keeps the identity key, so a later sign-in keeps
   the voice identity others have pinned; forget removes the identity key
   too. The profile's barrier is still set, so a sign-in of the same profile
   waits for this step.
5. **Domain.** Drop state; emit a `SessionEnded { session_id }` barrier delta.
   A new session for the same (server, account) does not start until the UI
   pump has acknowledged this barrier.

Deadlines bound only the graceful parts; after a deadline the remaining tasks
are aborted and joined before the next step.

**Sign-in after a sign-out.** The sign-in flow saves the token and the
remembered password to the keychain only after `connect` returned `Ok` for
that profile, so a sign-out still in step 4 cannot remove the new entries.
While a sign-out of the same profile is still running, `connect` waits for
its barrier (5 s) and then returns `BarrierPending`; the UI shows "Signing
out" and tries again, up to six times in a row, then returns to the form.
A `connect` that fails for any other reason after the password (and code)
were accepted ends the sign-in: nothing stays pending and the form shows.

### 3.6 Process shutdown

1. Quit is requested (window close with quit, tray Quit, `SIGTERM` on Linux)
   through `owncord-bridge`'s `Quit::request`. The windows close at once and
   the watchdog (step 6) is armed.
2. A foreground task (not a blocking call) runs `ClientHandle::shutdown()`
   within one 3 s deadline: teardown steps 1-3 and 5 for every live session
   in parallel, and any teardown already running (a sign-out), cut at 2 s;
   outbox and drafts handed to the persist writer, then the voice engine
   closed and **joined** in the time left (LiveKit tasks and libwebrtc
   callbacks end before the runtime does). The engine is closed even when a
   teardown was cut at the deadline.
3. The persist writer receives its own `Stop` message (it is not a child of the
   root cancellation token), flushes, fsyncs and closes (1 s).
4. Root token fires; remaining tasks end.
5. The bridge takes the runtime out of the `Global` and calls
   `shutdown_timeout(500 ms)`; then GPUI quits (`App::quit`). GPUI gives its
   own `on_app_quit` handlers only 200 ms (G-131), so the sequence runs
   before `App::quit`, never inside that handler. When the platform quits
   first, the handler runs steps 2-5 itself (or waits for the sequence
   already running) and returns only when they finished: no window is left
   to draw, and the watchdog bounds the wait.
6. A watchdog thread started at step 1 calls `process::exit` after 5 s, so a
   stuck keychain prompt or device call can never leave an invisible process
   holding the single-instance lock. It is disarmed when step 5 ends, so the
   final drops and the log flush after GPUI returns are never cut.
7. Windows session end (`WM_ENDSESSION`) is not handled yet. When it is, its
   handler in `owncord-app` is the one place that may block the UI thread: it
   runs steps 2-3 with the same deadlines, because Windows ends the process
   when the handler returns.

Every file write is atomic, so a crash at any point leaves files consistent.

---

## 4. State model

### 4.1 Shape

```
Client
 ├─ SettingsStore (authoritative settings, watch per key group)       owncord-client
 ├─ VoiceOrchestrator (CallOwnership, routes VoiceInbound/Output)       owncord-client
 └─ ServerSession (SessionId; one per signed-in (server, account))      owncord-core
     ├─ Connection: attempts, seq epoch + applied watermark, cseq, liveness, capabilities, clock
     ├─ DomainState (authoritative, tokio side): channels+categories, members+roles,
     │    permissions, read state, message windows, threads, DMs, voice rosters,
     │    typing, presence, polls, emoji/stickers, blocks, notices
     ├─ Subscriptions: focus, thread slot, window freshness            (section 4.8)
     ├─ Outbox: sole owner of local echoes                               (section 4.6)
     └─ Reducer: (DomainState, ServerEvent) -> Vec<Delta>  ──► DeltaAccumulator ──► EventPump
                                                                    │
  owncord-viewmodel entities (GPUI side) hold Arc rows, compute presentation data
                                                                    │ narrow cx.notify
                                                                    ▼
  views (only those observing the changed entity re-render)
```

The authoritative state lives on the tokio side so parsing and reducing never
touch the UI thread. Rows are immutable `Arc<...>` values shared by both sides.

### 4.2 Identity, normalisation, derived data

- Ids are newtypes over `i64` from `owncord-proto`. `ServerKey` is the TLS-3
  host key; persistence and secrets are keyed by `(ServerKey, UserId)`.
- Local echoes use `LocalId(client_message_id)` until reconciled.
- Repeating strings (user names, role names, emoji names) are interned as
  `Arc<str>`.
- The reducer computes only **server-truth** derived data: effective
  permissions per channel, member sort order, unread and mention counters.
- **Presentation** data (day dividers in the local timezone, author grouping,
  density-dependent layout, block-list filtering) is computed per window in
  `owncord-viewmodel` and invalidated by `theme_epoch`, the relevant settings,
  timezone changes and block-list changes. Never in `render`.

### 4.3 Event application

- Server events reach state only through `ServerSession::apply`, which
  dispatches by `ServerMsgType` to plain reducer functions per domain
  (section 5.5 maps every type). Nothing else mutates `DomainState`.
- Sequencing: see 4.5. A frame with `seq` at or below the applied watermark of
  the current seq epoch is dropped as a duplicate before decoding.
- A sequenced frame of a **known** type that fails typed decode is counted as
  applied (its `seq` is consumed, as on the server), sets `full_state_owed`, and
  arms a gap resume; the next `auth` carries `full_state: true`.
- Unknown server types are counted and ignored (forward tolerance within an
  epoch).

### 4.4 The Delta contract

- Every delta carries `session_id`, a per-session state revision `rev`, and the
  data itself: rows as `Arc<Row>`, never bare ids, so the UI never reads state
  newer than the delta.
- Kinds include `MessagesAppended { window, rows }`,
  `MessagesPrepended { window, rows }` (older history, rows oldest first;
  every row new to the window and older than its first row),
  `MessagesUnloaded { window, keys }` (rows that left the window without
  being deleted: eviction past the cap, trim at the live edge),
  `HistoryChanged { window, older, newer }` (history edges, 4.8),
  `MessageReplaced { row }`,
  `MessageRemoved { id }`, `EchoReconciled { local, row }`,
  `WindowSnapshot { window, rev, rows, stale }`, `ChannelTreeChanged`,
  `ChannelRemoved`, `UnreadChanged`, `MembersSnapshot`, `MemberChanged`,
  `MemberRemoved`, `PresenceChanged`, `RolesChanged`, `TimeoutsChanged`,
  `TypingChanged`, `VoiceRosterChanged`, `CallsChanged`, `VoiceRoomsChanged`,
  `SessionEnded`. Member profile and
  presence are separate rows (`MemberRow`, `PresenceRow`), so a status flip
  never touches the profile; an unknown status text reads as offline.
- Deltas from one source event form a group; groups are applied in source
  order and never split.
- Merge table for the accumulator (per key; everything else keeps order):

| Earlier | Later (same key) | Result |
| --- | --- | --- |
| Appended/Prepended(row) | Replaced(row') | Appended/Prepended(row') |
| Appended/Prepended(row) | Removed | both dropped |
| Replaced | Replaced' | Replaced' |
| Replaced | Removed | Removed |
| any message delta for a window | `WindowSnapshot` (rev >= its rev) | snapshot only (a `HistoryChanged` stays: a snapshot carries no edges, and the overflow snapshot does not re-send them) |
| `HistoryChanged` | `HistoryChanged` (same window) | last write wins |
| `MessagesUnloaded` | Replaced/Removed of its keys | no merge: the unload is a barrier |
| any delta for a channel | `ChannelRemoved` | ChannelRemoved only |
| Member/Presence change for a user | `MemberRemoved` | MemberRemoved only |
| any member, presence or member snapshot delta | `MembersSnapshot` | MembersSnapshot only |
| Presence/Typing | Presence/Typing | last write wins |
| `UnreadChanged` for a channel | `UnreadChanged` (same channel) | last write wins |
| a whole-value kind (`RolesChanged`, `TimeoutsChanged`, `VoiceRosterChanged`, `CallsChanged`, `VoiceRoomsChanged`, `PoliciesChanged`, `SidebarPinsChanged`, `CategoriesChanged`, `EmojiChanged`, `StickersChanged`, `DmRequestsChanged`) | the same kind | last write wins |
| anything for a session | `SessionEnded` | SessionEnded only |

- A property test applies random event sequences merged and unmerged and
  requires equal final view-model state.
- Accumulator overflow for one window (more than 2,000 rows pending) becomes a
  `WindowSnapshot` built by the reducer from its own state: no round trip, no
  `Busy`, no race with later appends (they carry a higher `rev`).
- Presence and typing are deltas (ordered against member removal), not mailbox
  values.

### 4.5 Connection, resume and liveness

Sequence of one attempt:

1. **Dial** through `Transport` (pinned TLS). A changed or first-use
   certificate pauses the session in `Paused(PendingCert)`: `last_seq`, the
   outbox and state are kept; the user's decision resumes it.
2. **`auth`** carries: `token`; `last_seq` = the **applied** watermark (not the
   last frame read); `active_channel_id` = the main pane's channel;
   `epoch` = `PROTOCOL_EPOCH`; `identity_public_key` = this device's voice
   identity key; `full_state: true` when owed; `wake: true` when a wake is
   suspected (informational for current servers). The next `auth` is built only
   after the reducer has drained the previous attempt's queue.
3. **`SERVER_BUSY`** before `auth_ok`: wait `retry_after_ms` (2.5-5 s) silently;
   on a first sign-in each refusal restarts the 20 s first-auth deadline, up to
   70 s in total.
4. **`auth_ok`**: if `replay_source` is `"none"`, start a new **seq epoch**:
   applied watermark = 0, duplicate filter cleared. Apply the policy fields
   (`upload_policy`, `game_activity_policy`, `video_bitrate_cap`,
   `notification_default`) every time.
5. **Leave owed**: if the user left voice while the socket was down, send
   `voice_leave` once now, before applying `ready`.
6. **Replay frames or `ready`** go through the reducer. On `ready`:
   capabilities are replaced from `ready.capabilities` (kept across replay
   resumes; reset per session; `auth_ok.game_activity_policy` outranks
   `capabilities.game_activity`), snapshots replaced by diff (unchanged rows
   keep their `Arc`), server clock set from `server_time_ms`.
7. **Post-auth re-sends**, in this order: `channel_focus` for the main pane's
   channel with `read: false`; `thread_focus` for the open thread, if any (the
   server does not carry it across a reconnect); `voice_watch` if a call is
   held here; E2EE re-announce, key-holder recomputation and re-offers if the
   call is held here (section 9.4); outbox re-sends (section 4.6);
   `activity_update`/`listening_update` only if they changed while offline;
   presence status only if the user changed it while offline (the server
   restores the saved status, and status is shared across devices).
8. **Stale windows** are revalidated (section 4.8).

Rules:

- **Reader and writer are split tasks.** The reader always reads, so protocol
  pings are answered and the server never sees a stalled consumer; the writer
  drains a bounded queue with a 10 s timeout per write and is never cancelled
  in the middle of a frame; `close` also has a timeout.
- **cseq**: the first sequenced frame on a socket must have `cseq` 1, each next
  one last + 1 (checked arithmetic). A gap keeps the connection open and arms a
  gap resume after a random delay: 1-5 s for the first gap, 5-15 s for the
  second, 15-30 s for later ones; the streak resets after a quiet minute.
  Servers that send no `cseq` skip the check.
- **Liveness**: JSON `ping` every 30 s; WS protocol ping every 25 s; the socket
  is dropped when no frame of any kind arrived for 62.5 s. Timers use
  `MissedTickBehavior::Delay`. **Wake detection**: a gap above 90 s between the
  monotonic and wall clock progress, a heartbeat tick more than 90 s late, or
  the network coming back sends a ping at once and shortens the deadline to
  15 s (never extending one already due sooner), and marks the next dials
  `wake`.
- **Backoff**: 1 s to 30 s, exponential with full jitter. The failure count
  resets only after a connection stayed healthy for 60 s, so a server that
  accepts and then closes is not redialled once a second. While it waits,
  `ConnectionState::Reconnecting` carries the next dial time (the offline
  banner's countdown, UI-07) and whether Retry now may cut the wait short;
  `Client::retry_now` sends the same signal as the network coming back, so
  it never shortens a `server_restart` or `SERVER_BUSY` wait. The user coming
  back to the PC counts as such a signal (D-269).
- **`server_restart`**: with `delay_seconds > 0`, stay `Connected` with
  `restart_at` set and show a countdown (D-266); first redial at `delay_seconds` plus a uniform offset in
  `[0, reconnect_spread_ms]` (a network-return signal does not shorten it);
  `delay_seconds = 0` cancels the countdown. After the drop and the next
  `ready`, a call that was held here rejoins with one ordinary `voice_join`
  (no `user_initiated`), as after any drop the server did not wait for
  (9.2).
- **Terminal outcomes** (only from the current attempt): auth failed, session
  replaced, protocol epoch unsupported, banned. Everything else retries.
- **Requests pending at the end of an attempt** fail with a typed `Offline`
  error (direct replies are not replayed), except outbox entries (4.6).

### 4.6 Optimistic sends and the outbox

- The tokio-side `Outbox` is the **only** owner of local echoes. View models
  receive echoes as deltas; a `WindowSnapshot` always includes the window's
  outbox entries, so a reload never drops or flickers an echo.
- `client_message_id` = `<13-digit ms>:<uuid v4>` with the time
  `max(server-corrected now, ready.capabilities.message_retry_floor_ms)`;
  minted once per logical message. The one exception: the server's clock is
  known from the first `ready`, so nothing is written before it, and when
  the PC clock is more than a minute off, a text entry no connection has had
  is given a new id then (a message with files keeps its own: the uploads
  name it). An id that was written never changes.
- The entries of a deleted thread are dropped with it. A `channel_delete`
  also means "no longer visible to you", so a channel's entries stay and are
  shown again if it returns; when the outbox is full, the failed entries of
  channels the session does not have make room.
- States: `Pending` -> `Sent` on `chat_send_ok` or the matching `chat_message`
  (either order; both idempotent), reconciled into the server row in place
  (below any server rows with lower ids, when the confirmation came after
  them; a row the window already holds is not shown twice).
  `Pending` -> `Failed` on `error` or after 15 s; a `Failed` entry stays
  reconcilable: a late `chat_send_ok`, a `chat_message` with its
  `client_message_id`, or (after a history refetch, which does not carry
  `client_message_id`) an acknowledgement by `message_id` turns it into the
  server row.
- After every `auth_ok`, each entry whose frame was written but not
  acknowledged is re-sent with the same `client_message_id`, once per
  connection and three times at most (a transport retry the protocol allows;
  the server answers `deduplicated: true` if it had committed it). The acknowledgement is merged by `message_id` into any row
  history already brought in.
- Writes are paced (D-264): at most 5 a second, in order per channel, and
  what was queued offline waits out a channel's slow mode. The 15 s count
  from the write, not from the send.
- User Retry reuses the same id. Expired ids are never re-minted silently: the
  text is kept for copying or discarding.
- After a restart, persisted entries show as `Failed` with Retry; they are
  never sent automatically.
- Limits: 64 messages, 128 KiB, age `min(24 h, message_retry_window_seconds)`,
  per (server, account). Sends with attachments wait in the outbox as
  held entries for their upload ids, then post one ordinary `chat_send`;
  expired upload ids are re-uploaded first (D-213).
- A sticker is an entry of its own, sent by its id and not kept for the next
  run (D-350).
- Forum posts and other idempotent creates use the same mechanism.

### 4.7 View models, navigation and visible panes

The main window layout is option D (D-27, section 10.1). Navigation therefore
models several visible conversations:

```
Navigator {
  server: Option<ServerKey>,
  main: Route,                       // channel, forum, search results, settings, ...
  members: bool,                     // the member list shows
  thread: Option<ChannelId>,         // the thread beside the chat (D-450)
  popout: Option<(Popout, ChannelId)>, // pins or threads, over the chat
  dm_tabs: OrderedSet<DmChannelId>,  // bottom-right tabs
  open_dm: Option<DmChannelId>,      // the DM conversation popup shown beside main
  direct_open: bool,                 // the Direct popup (DM list and requests)
}
```

`Navigator` is the single writer. From it the view-model layer publishes
`VisiblePanes { session_id, main_channel, thread, open_dm, window_focused,
main_at_bottom, dm_at_bottom }` to the client over a `watch`. Core derives from
`VisiblePanes`, and nothing else does:

- exactly one `channel_focus` (main channel, `read: false`) per change;
- the `thread_focus` slot;
- explicit `mark_read` for each visible pane the user is actually reading
  (window focused, scrolled to the bottom); reading short of the end comes as
  its own `Seen` command (D-274);
- notification suppression for visible panes while the window is focused.

| Entity | Scope | Notifies on |
| --- | --- | --- |
| `ServerList` | app | profile add/remove/reorder, connection badge |
| `ServerState` | session | connection state, self user, permissions, capabilities |
| `ChannelTree` | session | structure changes, unread transitions, voice participants per channel |
| `ReadState` | session | counters only |
| `MessageWindow` | each open conversation (main, thread, DM popup) | deltas for that window, freshness |
| `Members` | session | member and presence changes (rate-capped 10 Hz) |
| `Typing` | channel | set changes (<= 1 Hz) |
| `VoicePanel` | app | call ownership, timer, ping, secured state |
| `Speaking` | session | speaking set (mailbox-fed, <= 10 Hz) |
| `VideoTile` | one `VideoView` (section 9.6) | its view changed |
| `ComposerDrafts` | app, one draft per `DraftKey` (sign-in, conversation) | nothing observes it: the composer parks and takes back its text, picked mentions and reply; sign-in seeds it with the drafts kept on disk (D-273); a session end drops that sign-in's drafts |
| `Settings` | app | mirror of `SettingsStore`, per key group |
| `Navigator` | app | navigation changes |

Chatty signals live in their own small entities and are never fields of an
entity the message list observes. Row views cache on `(message_id,
edit_version, density, theme_epoch)`.

### 4.8 Subscriptions and freshness

The server publishes `chat_message`, edits, deletes, pins and reactions only to
subscribers of a channel's topic: the focused channel and the `thread_focus`
slot. Other readable channels get `channel_activity` hints only. DM events
reach participants whatever they focus.

- Core tracks for every `MessageWindow` whether it is **live** (main channel,
  focused thread, or a DM) or **stale** (anything else, including the recent
  channel cache).
- A window that loses its subscription is marked stale at once.
- On refocus: paint from cache, then revalidate (fetch after
  the newest known id, plus `messages/around` for the scroll anchor), then mark
  live. Nothing shows that the rows are from the cache. Edits and deletes missed while stale are picked up by the refetch.
- A channel or thread is read once more 2 s after it is focused: a message
  posted between its first read and the server applying the focus comes by
  neither.
- After every `auth_ok`, `channel_focus` and `thread_focus` are re-sent and
  every window except DM windows is revalidated; a DM window is revalidated
  too when it has never been fetched (opened while offline) and after every
  full resync (`replay_source: none`), when nothing was replayed.
- A revalidation reads the newest page and at most five `after` pages to
  reach the resident rows. When that does not reach them, the rows up to the
  newest fetched one are replaced by the newest page instead of merged, so the
  window never shows a hole; rows delivered live while the fetch ran stay.
- The `after` pages start at the newest row the window was complete up to,
  noted when frames stop (a dropped connection, a lost subscription), not at
  the newest row held: live rows can arrive above a gap (G-770).
- After a lost subscription or a full resync, the revalidation reads
  `before` pages down to the oldest held row instead (at most the pages
  those rows need plus five), so missed edits and deletes reach it; rows it
  does not read again are dropped.
- An age-restricted channel the viewer has not agreed to view, and its
  threads, count as not on screen: they are not focused, not read, and lose
  their rows (D-340, UI-112).
- A `channel_activity` hint for the channel on screen that names a message
  the window does not hold starts a revalidation: the message was stored
  before the focus took hold.
- A failed revalidation is tried again after 1, 2 and 4 s; after that a
  window on screen is read again 30 s later, and at once after the next
  `auth_ok`. Until a read lands, nothing in it counts as read: messages may
  be missing above what arrives live. A newer revalidation of a
  window stops the one still running for it.
- **History paging.** A window reads older history with `before` pages
  (`HistoryQuery::Before`, newest first, 100 rows) and, when it no longer
  reaches the live tail, newer history with `after` pages. Each end of a
  window has a `HistoryEdge` (`More`, `Loading`, `Failed`, `End`), sent as
  `HistoryChanged` whenever one changes, and always in the group of a
  window's first snapshot (until then the view treats `older` as
  `Loading`); older rows arrive as `MessagesPrepended` (core reverses each
  `before` page to oldest first and sends only rows the window does not
  hold), rows leaving the window as `MessagesUnloaded`. A window holds 500 rows at the live tail and up to
  2,000 once older pages are loaded; past that, an older page evicts the
  newest rows and the window detaches from the tail (`newer` is not `End`):
  live messages for it are held (up to 500, in order) instead of inserted,
  so there is no hole, and `after` pages bring it back: the page that
  reaches the end reattaches the window and appends the held rows. A held
  row that settles the user's own echo removes the echo (the row comes back
  with the tail). If held rows newer than where the window reattaches were
  dropped, the held rows are discarded and the window is revalidated from
  there, so there is no hole. At the live edge the list
  releases its history (`ClientHandle::release_history`) and the window
  trims back to 500 from the far end.
- One page per window at a time (either end), never while the window is
  revalidating; each page is one request (a failure sets the edge to
  `Failed` and the view asks again). A revalidation moves the window's page
  generation on (from a counter shared by all windows), so a page that
  arrives afterwards is dropped (its `Loading` edge goes back to `More` and
  is sent). Deleted ids are remembered per window (last 1,024) so a page
  never brings a deleted message back, and recent edits (last 256) are
  applied to the rows of a page or revalidation that started before them.
  While an older page is in flight, live rows do not evict from the top
  (the window runs over its cap until the page lands), so a busy channel
  cannot starve paging. Offline, pages and jumps to the present wait for
  the reconnect's revalidation.
- A revalidation of a detached window, a send from it and
  `ClientHandle::jump_to_present` replace it with the newest page; live rows
  held meanwhile that are newer than that page follow it.
- **Jump to a message** (`ClientHandle::jump_to_message`, D-171). A message
  the window holds is answered at once (`JumpTarget`, `found`). Otherwise
  the window gets an anchor and reads `messages/around` (100 rows, half
  before the message); the page replaces the rows and sets both edges, and
  live rows held for the window stay when the page reaches the tail. The
  anchor stays while `newer` is not `End`, so a reconnect or revalidation
  reads around the jumped-to message again (not around where the reader
  paged to since); the `after` page that reaches the tail, a send and
  `jump_to_present` clear it. A jump sent with the channel switch opens the
  window around the message. A jump while offline, or whose read failed
  because the connection dropped, is answered after the reconnect. A missing message (404, or
  another final refusal) answers `found: false`. Every change of the
  anchor moves the window's read and page generations on, even offline, so
  a reply to an older jump, a page in flight or a revalidation never lands
  on the new one. The accumulator keeps a jump answer behind its window's
  last snapshot. The list scrolls to the message with
  three rows of context above it and flashes it for 1.5 s (as the current
  client), drawn over the row so its height does not change.
- Every row carries its markup parsed once on the tokio side
  (`MessageRow::rich`, built only by `rich_of` over `owncord_text::parse`); the UI never parses. The client warms the parser on a
  worker at start (G-282). `MessageRow::mentions` carries the server's
  `mentions_everyone`, `mentions_here`, `mentions` and `mention_roles`
  (an edit replaces the users): only those are drawn as pings.
- History rows carry no `client_message_id` (the REST message shape omits
  it), so outbox echoes are reconciled by `chat_send_ok` and the
  `chat_message` broadcast.
- Fake-server session tests cover focus switching during reconnect, thread slot
  loss across reconnect, and a deleted message in a stale window.

### 4.9 Multi-server profiles

- Profiles are a list of `ServerProfile { key, display, last_user,
  last_known_epoch, order }`.
- Several `ServerSession`s are live at once, one per signed-in server, and one
  is shown (O-02, revised 2026-12-22, D-244; it holds only while B3 does).
  Switching servers signs nobody out. Servers that are not shown keep only
  channel tree, members, read state, unread counters and voice roster; no
  message bodies. One voice call at a time, whatever the server.
- Per (server, account): secrets, caches, outbox, settings overrides. Per
  server: TLS pins. Per peer: identity pins.

---

## 5. Protocol layer

### 5.1 Sources of truth

| What | Source | In this repo |
| --- | --- | --- |
| Message types, enums, error codes, `protocol_epoch` | OwnCord `protocol/schema.json` | `crates/owncord-proto/schema/schema.json`, generated by `build.rs` into `OUT_DIR` (never committed, never hand-edited) |
| Wire transcripts | OwnCord `protocol/fixtures/epoch-<N>/`, `link-url-normalisation.json` | `crates/owncord-proto/fixtures/` (copied, never edited) |
| Payload shapes and behaviour | OwnCord `docs/protocol.md`, `docs/api.md` | `owncord-proto/src/payloads/*.rs`, hand-written per domain, each struct citing its doc section |
| Shared pure parsers (pins, proxy host, voice URL, notify escaping) | OwnCord `Client/src-tauri/crates/owncord-parse` | git dependency |

One commit pins all four: `crates/owncord-proto/schema/OWNCORD_COMMIT`; the
`owncord-parse` `rev` must equal it (xtask check). At that commit the schema
has 44 client-to-server and 78 server-to-client types.

### 5.2 Envelope and decoding

- `Envelope<'a> { kind: &'a str, id, seq, cseq, payload: &'a RawValue }`
  parsed once on the tokio side; then decoded by type into the typed struct.
  `serde_json::Value` only for unknown types, and only to measure them.
- Payload structs ignore unknown fields (additive rule) and use `Option` or a
  default only where the protocol says a field is optional (checked by the
  type-flip contract test).
- `Debug` on envelopes and content-bearing payloads prints type, seq, cseq and
  size only (LOG-3).
- The lists a frame carries once (`ready`, `channel_activity`, `GET /dms`) are
  `Entries<T>`: an entry this build cannot read is left out and counted as a
  decode failure, the others are used (D-260).
- Every server time is RFC 3339 once decoded; the server also writes the
  database's `YYYY-MM-DD HH:MM:SS`, UTC (D-261, G-620).
- Limits: WS message and frame 2 MiB, `ready` and `auth_ok` 32 MiB (D-267);
  REST JSON 4 MiB default with per-route
  caps; serde recursion limit on.
- Outbound frames are built from typed structs only (`ClientFrame<T>`).
- `voice_e2ee_announce` always carries `identity_public_key`, `key_slots`,
  `bound_offers` and `video_decode`.

### 5.3 Versioning and epoch

- `PROTOCOL_EPOCH` is sent in `auth`. `auth_error` with
  `protocol_epoch_unsupported` (carrying `client_epoch`, `server_epoch`,
  `min_epoch`) is terminal and becomes "update this client" or "this server is
  older than this client" in the UI.
- `GET /api/v1/server-info` (no auth) reports the server's `protocol_epoch`
  before sign-in. The client stores `last_known_epoch` with a date per profile
  from it; the updater uses it (section 13).
- Additive changes within an epoch need no client change; features gate on
  `ready.capabilities` and the `auth_ok` policy fields, never on version
  strings.
- A breaking change (new epoch) is coordinated: server first, client second;
  this repo bumps fixtures and `OWNCORD_COMMIT` in one PR.

### 5.4 Keeping in step with OwnCord

- `scripts/update-protocol.sh <sha>` copies schema, fixtures and URL vectors
  from that commit, writes `schema/OWNCORD_COMMIT` and the `owncord-parse` rev;
  the diff is then reviewed frame by frame.
- `scripts/update-protocol.sh --check` (PR gate, the `xtask` job): re-fetches
  the pinned commit and fails on any byte difference, the fixtures folder of
  the schema's `protocol_epoch` included.
- The nightly real-server scenarios against OwnCord `dev` report drift.
- Contract tests: every s2c type in the fixtures is known or on a reviewed
  ignore list; every modelled frame decodes after placeholder substitution;
  c2s frames we build match fixture key sets and types; a coverage meter
  (journeys x types asserted) has a shrink-only baseline. Parity requires every
  epoch-2 s2c type to be decoded and asserted.
- Payload shapes are hand-transcribed because the schema does not carry them;
  generating them from a shared schema is proposed upstream (O-10).

### 5.5 Protocol handling table

Every server-to-client type at the pinned commit (78) and its owner in core.
Each type's delivery class (sequenced and replayable, unsequenced, or a direct
reply matched by envelope `id`) is taken from the delivery table in OwnCord's
`docs/protocol.md` at the pinned commit; the checked copy is
`owncord-proto/tests/classes.rs`, which fails when a type is missing from it.

| Domain (reducer) | Types | Notes |
| --- | --- | --- |
| Connection (`connection`) | `auth_ok`, `auth_error`, `ready`, `pong`, `error`, `server_restart`, `server_settings` | Codes map per 5.6; `SERVER_BUSY` arrives as `error` before `auth_ok` |
| Messages (`messages`) | `chat_message`, `chat_edited`, `chat_deleted`, `chat_bulk_deleted`, `chat_pinned`, `reaction_update`, `message_link_previews`, `chat_send_ok`, `chat_forward_ok` | Topic-scoped (4.8); DMs always delivered |
| Polls (`polls`) | `poll_update`, `poll_create_ok`, `poll_vote_ok`, `poll_end_ok` | The poll sits on its message row. Every update holds the whole count with a rising version, so the newest wins, also over a page read earlier. Votes are not shown before the server's answer. A create keeps its `client_message_id` on a retry, so a lost answer never posts twice |
| Forwarded messages (`session/forward_actions`) | `chat_forward_ok`; the copy itself is a `chat_message` with a `forward` block | One request per place, one after the other, and the user's text as an ordinary message after it. Each keeps its `client_message_id` on a retry, so a lost answer never posts twice |
| Threads and forums (`threads`) | `thread_changed`, `thread_deleted`, `thread_follow_update`, `thread_create_ok`, `thread_update_ok`, `thread_follow_ok`, `forum_post_create_ok` | Gated on `capabilities.threads`/`thread_follows`/`forums` |
| Sidebar (`channels`) | `channel_create`, `channel_update`, `channel_delete`, `channel_categories`, `sidebar_pins_update`, `sidebar_pin_ok`, `nsfw_ack` | `sidebar_pins_update` ordered by `rev` |
| Read state (`read_state`) | `read_state`, `mention_count`, `channel_activity` | `channel_activity` is the hint for unsubscribed channels |
| Members and roles (`members`) | `member_join`, `member_update`, `member_update_batch`, `user_update`, `member_ban`, `roles_update`, `member_timeouts` | Permissions recomputed in the reducer |
| Presence and typing (`presence`) | `presence`, `presence_batch`, `typing` | A full `presence_batch` replaces the presence set |
| Emoji and stickers (`assets`) | `emoji_update`, `sticker_update` | Full sets |
| DMs and calls (`dms`) | `dm_channel_open`, `dm_channel_close`, `dm_request`, `call_incoming`, `call_declined` | Not replayed; recovered from `ready` or REST |
| Voice signalling (`voice` -> `VoiceInbound`) | `voice_state`, `voice_leave`, `voice_token`, `voice_config`, `voice_moved`, `voice_disconnected`, `voice_channel_session`, `voice_roster`, `voice_speaking`, `voice_watching`, `voice_room_warning`, `voice_text_chat`, `voice_e2ee_announce`, `voice_e2ee_offer`, `video_bitrate_cap` | Routed through call ownership (9.2); E2EE frames ordered with roster changes |
| Policies (`policy`) | `upload_policy`, `game_activity_policy`, `notification_default` | Also carried on every `auth_ok` |
| Moderation and safety (`moderation`) | `mod_queue`, `mod_action`, `appeal_status`, `join_alarm` | |
| Plugins (`plugins`) | `command_reply`, `plugin_broadcast` | |

### 5.6 Errors from the server

- WS `error` frames carry `code` (generated `ws_codes`) and the request `id`;
  the request's caller receives a typed `ApiError`. REST errors carry
  `error` (generated `rest_codes`).
- One mapping table in `owncord-ui::errors` turns each code into a user message
  key and an action (retry, re-sign-in, update, none). Codes with dedicated
  flows: `SERVER_BUSY` (silent wait), `RATE_LIMITED` (cooldown),
  `REQUEST_TIMEOUT` (request failed, not applied), `SESSION_REPLACED`,
  `protocol_epoch_unsupported`, `NOT_KEY_HOLDER` (voice state resync).
- Unknown codes map to a generic message with the code shown for support.

---

## 6. Error model

### 6.1 Types per layer

Each crate has its own `thiserror` enum; errors are typed until the UI turns
them into text. No `String` errors across crate boundaries; no `anyhow` outside
`xtask` and tests.

| Layer | Error | Notable variants |
| --- | --- | --- |
| proto | `DecodeError` | `{ kind, path, reason }` (no payload content) |
| text | none (parsers are total: bad input becomes plain text) | |
| crypto | `CryptoError` | `BadFormat`, `BadSignature`, `UnpinnedKey`, `EpochRollback`, `Binding` |
| transport | `TransportError` | `Dns`, `Connect`, `Timeout(phase)`, `PinRejected(PendingCert)`, `Tls`, `Http { status, api_code }`, `BodyTooLarge`, `Redirect`, `ForeignOrigin`, `Proxy`, `Io` |
| persist | `PersistError` | `Io`, `Corrupt { file }`, `NewerVersion`, `Permissions` |
| platform | `PlatformError` | `Unavailable(feature)`, `Denied`, `Timeout`, `Os { code }` |
| core | `SessionError`, `ApiError` | `Terminal(TerminalReason)`, `Paused(PendingCert)`, `Retryable(cause)`, `Offline`, `Api { code, status }` |
| voice-api | `VoiceError` | `TokenExpired`, `Connect`, `E2ee(CryptoError)`, `Microphone`, `Superseded`, `HeldElsewhere` |
| client | `ClientError` | wraps the above with the operation that failed |

`PinRejected` comes from the verifier as a typed rustls error that the
transport finds by walking `Error::source()`; there is no shared "last
handshake" state.

### 6.2 What reaches the user

- The UI receives `UserError { severity, title: Text, detail: Option<Text>,
  action: Option<UserAction>, code: ErrorCode }` built by one mapping per error
  type in `owncord-ui::errors`. Raw server strings are shown only after
  sanitising (control and bidi characters removed, length capped) and only
  where the protocol defines them as user text (ban reasons, notices).
- Certificate, auth, epoch and ban outcomes have dedicated screens, not toasts.
- Every shown error is logged with its `ErrorCode` (no secrets, no content).

### 6.3 Retry policy

| Operation | Retry |
| --- | --- |
| WS session | Automatic (section 4.5); never on terminal reasons |
| Idempotent GET | Up to 3 attempts, jittered backoff, on network errors, 5xx and 429 (honour `Retry-After`) |
| Non-idempotent REST | Never automatic; the user retries |
| Chat send and other `client_message_id` creates | One transport re-send per reconnect with the same id, three at most (4.6); otherwise user Retry with the same id |
| Uploads | User-resumed; 30 s stall guard |
| Image fetch | Negative cache 30 s with backoff; never per frame |
| Voice join | On user action, once for a held call the server dropped while the socket was away or restarting, and for a lost media room of a held call up to 5 min (9.2) |
| Voice token | Every 4 min during a call, and soon after a resumed socket; asked again after 61 s without an answer (9.2) |
| Keychain calls | 10 s timeout; read-back after write; no loop |

### 6.4 Panics

- Production code does not panic by policy (section 1). Release profile:
  `overflow-checks = true`, `panic = "unwind"` (needed to contain decoder
  panics with `catch_unwind` at the image pool boundary).
- The panic hook (installed first in `main`) records thread, location, message
  and backtrace to the crash log, flushes, then defers to the default hook.
  Secrets are `Secret<T>`, so a panic message cannot contain one.
- A panic in a tokio task surfaces as `JoinError`; its owner treats it as a
  failure of that subsystem (voice leaves with an error). Nobody waits for a
  session task, so it reports its own end: the server's page says the
  connection stopped and offers to try again.
  A panic on the GPUI thread ends the process with a crash record.
- Native crashes: a signal-safe one-line record (Linux) and an unhandled
  exception filter (Windows); no full memory dumps.

---

## 7. Security architecture

Requirements with stable IDs; PRs and tests cite them.

### 7.1 Transport and pinning

- **TLS-1** One connection factory: every connection (REST, WS, downloads,
  uploads, images, LiveKit signalling and its HTTP, update metadata, external
  content) is built by `owncord-transport`. The one other way out is YouTube's
  player, which fetches its video itself (D-456); it never talks to an OwnCord
  server. Enforced by `check-egress`.
- **TLS-2** First-use and changed certificates fail inside the handshake; no
  application byte reaches an unconfirmed server.
- **TLS-3** Pin = SHA-256 of the leaf DER, lowercase colon-hex; key from the
  shared `owncord-parse` normalisation (port, case, IPv6 brackets).
- **TLS-4** Only the user's confirmation of a certificate the client observed,
  the public-CA renewal rule for DNS names (never IP hosts), or an invite link
  the user opened or pasted that names the certificate of a server without a
  pin (D-488), writes a pin. Deciding never writes.
- **TLS-5** The confirmation API takes an opaque `PendingCert` from the failed
  handshake. First use shows host and full fingerprint; a change shows old and
  new, uses warning styling, defaults to Cancel and needs a deliberate second
  action.
- **TLS-6** TLS 1.2/1.3 with rustls safe defaults; one `CryptoProvider`
  (aws-lc-rs) installed once; no OpenSSL or native-tls.
- **TLS-7** LiveKit signalling uses the server pin (section 9.3); `direct_url`
  is used only when both the server host and `direct_url` are loopback
  (`owncord_parse::voice::validate_voice_url`).
- **TLS-8** The client builds file, avatar, banner, emoji and preview-image URLs
  itself from the server base and a validated relative path
  (`/api/v1/files/{id}`, ...). Absolute URLs from the server, or relative paths
  that resolve to another origin, are refused (`ForeignOrigin`). The bearer
  token is sent only to the pinned origin. Tested in `ImageStore` and the
  download API.
- **TLS-9** The server REST client must not follow redirects
  (`redirect::Policy::none()`) and must be HTTPS-only (except NET-2); a 3xx is
  an error.
- **TLS-10** All transports use one proxy policy: by default no proxy for the
  OwnCord server (`no_proxy()` on every reqwest builder), until a user setting
  applies one to REST, WS and LiveKit alike.
- **TLS-11** Pinned configs must disable TLS session resumption, or clients are
  rebuilt when that host's pin changes or is forgotten.
- **TLS-12** The pin file is written atomically, owner-only, one writer per
  process; a corrupt file is an error shown to the user, never replaced by an
  empty store; it is this client's own file.
- **TLS-13** The verifier does no I/O: memory first, disk write queued.

### 7.2 Network input

- **NET-1** `ServerAddr` accepts `host`, `host:port`, `https://host[:port][/]`;
  rejects userinfo, other schemes, empty host, any path other than `/`,
  control characters and whitespace. Hosts are keyed in punycode. What a user
  typed or pasted goes through `ServerAddr::parse_typed` first (D-268).
- **NET-2** Plain HTTP only to loopback IP literals, and only in tests
  (`AddrPolicy::allow_plain_loopback`): the app has no setting for it, because
  `http://` and `https://` of one address share a server key.
- **NET-3** Byte caps: WS 2 MiB (`ready` and `auth_ok` 32 MiB); REST per route, read by streaming
  (`Content-Length` then a counting reader).
- **NET-4** Bounded queues everywhere (section 3.3).
- **NET-5** Checked or saturating arithmetic on every wire counter.
- **NET-6** Server strings are plain text: control characters stripped, length
  capped, bidi isolated.
- **NET-7** Timeouts on connect, handshake, auth reply, each REST call, each
  download (idle and total), LiveKit connect, keychain calls.

### 7.3 Secrets

- **KEY-1** OS keychain only, service `com.owncord.native`, via `keyring-core`
  with the store crate named per target; a build without a real backend does
  not compile; every write is read back.
- **KEY-2** Accounts `token:{userId}@{host}`, `password:...`, `identity:...`,
  `outboxkey:...`; never the current client's entries.
- **KEY-3** Never on disk in plain text: tokens, passwords, partial tokens,
  TOTP data, identity private keys, room and frame keys, LiveKit tokens,
  unsent message text.
- **KEY-4** No Secret Service available (D-486): default "do not remember" with an
  explanation; an opt-in sealed-file fallback with a visible warning.
- **KEY-5** `Secret<T>` (`secrecy` + `zeroize`) for every secret: redacted
  `Debug`, one `expose_secret()` site per use, zeroized on drop.
- **KEY-6** Sign-out and forget remove keychain entries, memory copies, the
  server session and caches for that (server, account). Sign-out keeps the
  identity key, so signing in again keeps the voice identity others have
  pinned; forget removes it too. What is to go is noted in `profiles.json`
  (`leftovers`: server key, account and which parts, at most 256, no secrets)
  in the same write that takes the account or the server off the list, and
  leaves that list only once the system keychain was asked and all of it is
  gone; it is tried again at each start and after each sign-in. A sign-in takes
  back what it uses.
- **KEY-7** Dropped: the Linux app stays visible to the crash recorder (D-500).
- **KEY-8** Keychain calls run on the blocking pool with a 10 s timeout, show a
  "waiting for keyring" state when slow, and are never on the B1 critical path
  (the token is read after the skeleton UI is painted).

### 7.4 Voice E2EE

Byte-compatible with the current client (section 9.4 has the protocol).

- **E2E-1** One crypto family: aws-lc-rs (ECDH with the reusable
  `agreement::PrivateKey`, ECDSA P-256 fixed signatures, HKDF, AES-GCM); the
  fallback is RustCrypto (`p256`, `hkdf`, `aes-gcm`, `sha2`), never ring,
  whose ECDH key is single-use.
- **E2E-2** Identity pin sets: up to 5 keys per `{host}:{userId}`, a new
  verified key is added and surfaced, never replaces; past 5 a new key is
  blocked.
- **E2E-3** This client is a new device with its own identity key, sent in
  `auth.identity_public_key` and every announce.
- **E2E-4** Key material is zeroized on leave, never logged, never in `Debug`.
- **E2E-5** Fail closed: no room key, no publish; no unencrypted fallback;
  unencrypted remote tracks are not subscribed; an unverified peer is never
  shown as verified.

### 7.5 Untrusted content

- **REN-1** Own bounded, linear-time markup parser (input cap, nesting depth
  16, depth counter); no backtracking regex on user text.
- **REN-2** HTML renders as text.
- **REN-3** Clickable links only for `http`/`https` and internal
  `owncord-next://` routes (the parser keeps any other link as its source
  text); masked links show the real host and ask unless the domain is
  trusted; mixed-script hosts shown in punycode.
- **REN-4** `<@id>` and `<@&id>` resolve by id; `@name` and `#name` by name
  against the member and channel stores, the way the current client does;
  `@everyone` and `@here` only when the server marked the message as
  mentioning everyone; nothing unresolved is drawn as a mention.
- **REN-5** Code highlighting off the UI thread, size cap 20 KB, backtrack
  limit and time budget, plain text above the cap.
- **REN-6** Bidi controls isolated; zero-width and combining-mark floods capped.
  Message text is drawn without the characters that force a direction and with
  at most four marks on a letter. Editing and copying use the text as sent.
  Where only the start of a message is known (the quote over a reply, the
  preview of a forum post), a spoiler that does not close hides what follows.
- **REN-7** No embedded web content but YouTube's player, in a web view that
  loads nothing else, keeps nothing and can ask the app for nothing (D-456).
- **REN-8** Notification text is plain; Linux escapes body markup when the
  server advertises it; Windows toasts are built through the API.
- **IMG-1** Decoders: PNG, JPEG, GIF, WebP only, each called through its
  format-specific decoder (`png`, `zune-jpeg`, `gif`, `image-webp`). GPUI's
  dependency enables many more `image` features, so feature flags cannot
  restrict formats; format choice is ours in code, and the generic entry points
  are disallowed by lint. No network SVG.
- **IMG-2** Format from magic bytes; Content-Type and extension are hints.
- **IMG-3** Header first: refuse side > 16,384, > 40 MP stills, > 16 MP per
  animation frame, > 1,000 frames, > 256 MiB decoded, > 16 MiB input; decoder
  limits set too, for PNG when it is built (32 MiB until the pixels). A GIF's
  frames are each held to the limits by the size they state, which may pass the
  canvas. A WebP whose bitstream has another size than its container declares,
  or whose metadata goes on after the end of the file, is refused, and so is a
  lossless one with more than 4,096 groups of Huffman codes or more of them
  than blocks (`patches/README.md`).
- **IMG-4** Decode on a bounded pool with a time budget and `catch_unwind`;
  failure is a placeholder.
- **IMG-5** A helper-process decode sandbox is required before any C decoder.
- **IMG-6** Video frame size ceilings checked before allocating.
- **IMG-7** GPUI never fetches: `App::set_http_client` is not called, `img()`
  gets only `ImageStore` render images or bundled assets.

### 7.6 External content, files, links, deep links

- **EXT-1** Nothing fetched from third parties until the user opted in per
  server profile; consent is checked in the client data layer, not per view.
- **EXT-2** HTTPS on 443 only; resolve, vet every address against the shared
  block list, dial only vetted addresses, manual redirects (max 3, re-checked).
- **EXT-3** Streaming byte caps, sniffed content types, concurrency and total
  byte budgets, deadlines.
- **EXT-4** A separate web-PKI client: no cookies, no OwnCord token, no version
  in the User-Agent.
- **OPN-1** Open only `http`, `https`, `mailto`, `tel`, re-serialised by `url`.
- **OPN-2** Never through a shell; a URL starting with `-` is refused; AppImage
  environment cleaned for child processes.
- **OPN-3** Executable types warn and prefer "Show in folder".
- **FIL-1..6** Native save dialog; sanitised suggested names (reserved names,
  streams, bidi, length); `.part` then rename, no symlink following,
  Mark-of-the-Web on Windows, no exec bit on Linux; displayed type from sniffed
  bytes; uploads send base names only and respect `upload_policy`; caches
  owner-only, capped, per (server, account), wiped on sign-out.
- **DL-1** Strict deep-link grammar (`invite`, `message`, `channel` routes,
  positive `i64` ids, `host` via `ServerAddr`, <= 2 KiB).
- **DL-2** A deep link only navigates or pre-fills; anything else asks.
- **DL-3** The URL is the single argument after `--`.
- Design of DL-1..DL-4, the tray and notifications:
  `docs/architecture-notes/platform.md`.
- **DL-4** Single-instance IPC (tokio Unix socket / named pipe, D-41): Unix socket in
  `$XDG_RUNTIME_DIR` with mode 0600, or a named pipe restricted to the user SID
  and rejecting remote clients; messages length-prefixed, <= 4 KiB.

### 7.7 Diagnostics, logging, updates, supply chain

- **DIAG-1** No telemetry. **DIAG-2** Panic hook as in 6.4. **DIAG-3** No full
  memory dumps. **DIAG-4** Support bundles: redaction pass, preview before
  sharing, no content. **DIAG-5** Owner-only, rotated logs (5 x 5 MiB).
- **LOG-1** Never logged: passwords, tokens, partial tokens, TOTP data, LiveKit
  tokens or full signal URLs, full invite codes, keys, message content, search
  text, clipboard, other users' IP addresses.
- **LOG-2** Allowed: event kinds, ids, sizes, durations, error kinds, hosts,
  public fingerprints, type names, close codes.
- **LOG-3** Redaction by type: secret- and content-bearing types have
  hand-written `Debug`.
- **LOG-4** Peer strings logged escaped and truncated.
- **LOG-5** Release level `info`; one facade (`tracing`); the `log` output of
  LiveKit and libwebrtc is bridged into `tracing` with those targets capped at
  `warn` (the signal URL carries the access token).
- **UPD-1..6** Section 13.
- **SUP-1..7** Committed lockfile and `--locked`; pinned toolchain;
  `cargo-deny` per PR; exact pins for GPUI, gpui-kit and LiveKit; libwebrtc
  archive verified by SHA-256; actions pinned by SHA; new-dependency checklist.
- **UNS-1..4** Section 2.4 item 3; Windows process mitigations (safe DLL search,
  image-load policy, Control Flow Guard); Linux PIE, RELRO, NX checked at
  release.

### 7.8 Security tests (per PR unless noted)

Zero bytes before trust; mismatch; renewal; stale-state; redirect; proxy env;
oversize bodies and frames; resumption after forget; wire counter extremes;
address vectors; egress inventory; canary secrets through sign-in with TOTP, a
WS session, a voice join on a local LiveKit server, a forced panic and a support
bundle (no sentinel in logs, panic output, bundle or files); redacted `Debug`;
real keychain read-back; file permissions; E2EE golden and negative vectors;
markup, image, file-name, deep-link and broker vectors; fuzz corpus replay.

---

## 8. Performance architecture

- **Draw on demand.** Nothing requests frames continuously. Caret blink only in
  a focused composer and stops after 30 s; spinners only while loading and
  visible; animated images only while visible, focused and allowed; one
  coalesced timer for relative timestamps. CI asserts `frames_drawn` stays flat
  while idle (B7).
- **UI thread receives ready data.** Parsing, reducing, markup parsing, image
  decode and E2EE happen off the UI thread; deltas are applied once per wake
  with an event-boundary work cap (B13).
- **Message list.** GPUI `list`/`ListState` (variable height), anchored by
  `(message_id, offset)`, tail-follow at the bottom, prepend without jumps.
  Heights cached by `(message_id, edit_version, width bucket 8 px, density,
  font scale, theme epoch, reference epoch)` in a bounded LRU, where the
  reference epoch moves when members, roles, channels or emoji change (they
  decide chip widths); image rows reserve their final
  size from attachment dimensions. Markup parsed once per `(message_id,
  edit_version)` into `Arc<RichText>`; highlighting lazy and capped. Resident
  window 500 rows per open conversation (2,000 while scrolling history); recent
  channel cache of 100 rows for 8 channels, stale-marked (4.8).
  `owncord_ui::MessageList` maps the window's `ListChange`s onto the
  `ListState` (rows in place become remeasures, G-220), keeps the anchor by
  message key across a snapshot (to the next newer row when the anchored one
  is gone) and asks its owner for pages through `MessageListEvent`
  (`NeedOlder` within 30 rows of the oldest held row, `NeedNewer` likewise
  while detached, `AtLiveEdge` to release history, `AtBottom` for read
  state); a `Failed` end is asked again at most every 2 s. It never calls
  the client: the feature does. With no rows it draws placeholder rows
  until the window's older end is `End`, then the feature's start view
  ("Welcome to #name", UI-07).
  The reference epoch is a hash of every member name, handle and role
  list, role name and colour, channel name and the reader's id; when it
  moves, the feature rebuilds its name index and calls
  `MessageList::remeasure_all`, which keeps the reader's row in place
  (G-226). Presence and voice updates do not move it.
- **Message bodies.** `owncord_ui::RichTextView` draws a row's `RichText` at
  the current client's look on theme tokens: one GPUI text per block, with
  styled runs for marks, chips (mentions, roles, channels, timestamps; no
  padding or radius, G-225), links and spoilers; headings, subtext, lists,
  quotes up to depth 2 and code blocks with a copy button. What runs refer
  to resolves through a `Resolve` the feature supplies (`feat-chat`
  `ChatResolve` over a `NameIndex` built once per reference epoch, so a
  drawn row does no scans): names by id, `@name` by handle with the current
  client's trailing `.`/`-` fallback, roles with colours, channels by name
  and id, the signed-in user (from `ServerList::user`), and `<t:..>` times
  in the reader's zone. The server decides what pings: `MessageRow::mentions`
  carries its honoured `@everyone`/`@here` and its user and role lists, an
  `@name` resolves only among the listed users, a role it did not list is
  plain text, and `<@me>` highlights only when listed; an unknown user,
  deleted role or a message link to a channel the reader cannot see is
  plain text. Clicks come back as
  `RichAction`s; links open only through `owncord_text::link::check_link`
  (`owncord_ui::link_to_open`), and a link the policy says to confirm stays
  shut until the confirm screen exists. A click inside a closed spoiler
  opens it; once open, the link or chip under it acts. Spoilers the reader
  opened are kept per message for the open window.
- **Images.** `ImageStore`: request de-duplication, fetch limits (6 per server,
  16 global), visibility-epoch cancellation, decode to display size,
  byte-weighted `quick_cache` caches with pinning of visible entries
  (thumbnails 96 MB, avatars 16 MB, emoji 16 MB, global ceiling 160 MB, halved
  under memory pressure or when minimised).
- **Startup.** Phase 0 runtime and window (<= 120 ms), phase 1 skeleton from
  the local snapshot (<= 150 ms), phase 2 cached structure (<= 250 ms), phase 3
  keychain read and network, phase 4 lazy subsystems (voice stack, emoji data,
  highlighter, updater). Startup REST calls batched (`/batch`, max 20).
- **Memory.** Bounded queues, interning, shared `Arc<str>` bodies, eviction on
  channel leave, server switch, minimise and memory pressure; allocator choice
  by soak data.
- **Video.** Section 9.6.
- **Measurement.** `tracing` spans, Tracy behind a `profiling` feature,
  always-on counters (frames, queue depths, drops, cache bytes), and
  `--bench scroll|startup|idle|video-grid` against a local fixture server
  producing JSON.
  B5 runs as `owncord-app`'s `scroll` example (feature `bench`, which turns on
  GPUI's `profiler` feature): the real shell over a 10,000-message
  `owncord-bench` channel, wheel events injected through
  `Window::dispatch_event`, and GPUI's own `FrameTiming` (draw start and end,
  per-phase time) read through `FrameTimingCollector`, so we keep no frame
  recorder of our own. The `Perf` workflow runs it under Xvfb and lavapipe
  nightly and on PRs that touch the list, and fails above a CPU-side draw
  p99 of 6 ms.

---

## 9. Media architecture

### 9.1 Engine

One engine for both OSes: the LiveKit Rust SDK with prebuilt libwebrtc, in
`owncord-voice`, behind `trait VoiceEngine` (`owncord-voice-api`). The existing
Linux native voice modules of the current client are the starting point (reuse
map, section 17), copied with source path and licence header, stripped of the
command layer. Windows uses the same code with Windows device and capture
backends.

LiveKit version: `livekit =0.13.0`. If the E2EE interop probe fails on
0.13, fall back to the version the current client ships,
with its patch (D-07). Shared music and share sound need stereo, which 0.13.0
cannot negotiate, so the crate carries a small patch (D-291).

### 9.2 Call ownership and routing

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
    user out of it, and is left too. A call held on another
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
    within 5 s of a resume, ends it as a call moved to another device.
  - Core reads who is in a channel from a `voice_roster` only between the
    `voice_token` and the `voice_config` of a join; after a resume the frame
    brings keys and watch sets.
  - A drop the server did not wait for (D-255; it keeps a call 15 s) is no
    end: a `ready` roster without the user, or their own `voice_leave`
    replayed within 5 s of a resume or while the media room is lost too, is
    followed after 1 s by one join without `user_initiated`. When a
    `voice_state` in that second shows the user in a call on another device,
    the call is there now and no join follows. A refusal of that join, or a
    `voice_disconnected`, ends the call and tells the user.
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
- libwebrtc and audio devices initialise on first join only. Linux raises
  `RLIMIT_RTPRIO` through `owncord-platform` before first join.

### 9.3 Signalling TLS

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
  in tests (NET-2); no userinfo. The pin is read at each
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

### 9.4 E2EE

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
  never missed across a reconnect. After every frame core also compares its
  roster with what it signalled so far and signals the difference, so the
  machine and the screen always have the same people in the call.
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
- Interop: golden vectors per PR; live calls against the current client
  (`tests/interop`, D-58) on path-filtered PRs and nightly, and as a required
  manual check for voice PRs.

### 9.5 Audio

- Capture: `cpal` (WASAPI; PulseAudio protocol with ALSA fallback) -> 10 ms
  frames -> libwebrtc APM (echo cancellation, noise suppression, gain
  control) -> RNNoise (`nnnoiseless`: the enhanced suppression, and the
  gate's speech probability) -> input volume -> voice gate ->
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

### 9.6 Video into GPUI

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
  earliest (O6).
- **Path C (zero-copy native buffers):** phase 5 at the earliest, only if
  measurements demand it.
- Ceilings (16,384 px side, 8K) before allocating. Local previews use the
  same path, capped to tile size and 30 fps.
- Pop-out tiles are separate GPUI windows with a view of their own.
- The call announces the video formats libwebrtc finds a decoder for on this
  PC, out of VP8, H.264 and VP9 (D-281).

### 9.7 Capture

| Source | Linux | Windows |
| --- | --- | --- |
| Camera | GStreamer (v4l2/PipeWire), ported | Media Foundation, our own reader (D-283) |
| Screen and window | Our own pipeline (D-290): portal and PipeWire on Wayland, X11 with in-app picker, GStreamer encoders | Our own pipeline (D-290): WGC or DXGI with in-app picker, Media Foundation hardware encoder |
| App audio | PulseAudio protocol per-app capture (X11), session audio on Wayland | WASAPI process loopback (ported) |
| Music share track | ported | ported |

Codecs as today (VP8 default, H.264, VP9; AV1/H.265 gated); a shared screen is
H.264 where the graphics card makes it. The screen pipeline: `docs/screen-share.md`.

### 9.8 Other media

- Inline audio attachments and voice messages: `symphonia` + `cpal`. Recording
  a voice message: the capture path of 9.5 on a stream of its own, encoded with
  `opus-pure` while it records (D-471).
- Inline video attachments: poster frame with "open externally" until O-05 is
  decided.
- Animated GIF/WebP: lazy frame decoding a few frames ahead, caps per
  animation; plays while on screen, for ten seconds in a message (D-218).

---

## 10. UI architecture

### 10.1 App shell: option D

Decided layout (D-27). Regions:

| Region | Content |
| --- | --- |
| Top bar (one bar, about 40 px) | Server tabs (with unread markers and an overflow rule), centred search (Ctrl+K jumps, Ctrl+F searches messages; UI-09), connection state with ping, member-list toggle, minimise/maximise/close. Empty space drags the window; double click maximises |
| Left sidebar | Server header (icon, name, how many are online; UI-79), channel tree (categories, text and voice channels; voice participants listed only under their voice channel, with a speaking ring); below it the **voice panel** when a call is held here: row 1 status and call timer, row 2 channel name, Secured chip and ping, row 3 buttons (camera, screen share, music, hang up). No participant tiles. Mic and deafen live on the user bar |
| Main pane | The `main` route: channel header, message list, typing line, composer; or another feature's content in place of the chat, such as a forum (D-330) |
| Right side | The open thread, then the member list, each with a column of its own; search results take their place. Pins and the thread list float over them in a pop-out (UI-80, D-450) |
| Bottom bar | User bar under the sidebar (avatar, name and status, mic, deafen, settings); open DM tabs and the labelled **Direct** button at the far right. A DM tab or Direct opens a conversation popup above the bar beside the main channel |
| Overlay host | Every modal (also the media window, UI-98), popover, context menu, tooltip, toast and quick switcher |

Additional windows: video pop-outs, optionally a compact incoming-call window.

### 10.2 Navigation

- `Navigator` and `VisiblePanes` (section 4.7) live in `owncord-viewmodel`.
  `Route` is a typed enum (`Connect`, `Channel { server, channel }`,
  `Search`, `Settings { tab }`, ...); the panels and DM popups are
  separate fields, not routes. A forum is a channel route whose content is not
  a chat (D-330).
- Features register destinations in a `DestinationRegistry` at start; the shell
  renders what the registry returns and never names features.
- Deep links and notification clicks parse to a navigation change (strict
  grammar), then go through the confirmation rules (DL-2).
- Keyboard focus routing: exactly one composer has focus (main or DM popup);
  actions in the `Composer` context go to the focused one.

### 10.3 Component facade over gpui-kit

- `owncord-ui::kit` wraps the gpui-kit widgets we use in our own types and
  props. Features import only `owncord_ui::*`; GPUI core types are re-exported
  by `owncord-ui`. A breaking gpui-kit release changes one crate. `gpui-kit`
  is used with `default-features = false` plus the features we need.
- Shared composite components in `owncord-ui`: `MessageList` (instantiable per
  conversation: main, thread, DM popup, search results, moderation evidence),
  `RichTextView`, `ComposerEditor` (multiline, IME, undo, inline mention
  tokens, caret-anchored popups), `MemberRow`, `ChannelRow`,
  `VoiceParticipantRow`, `AttachmentView`, `VideoTileView`.
- `ComposerEditor` builds on gpui-kit's input (IME through
  `EntityInputHandler`); if the IME probe fails, we implement the input handler
  ourselves inside the same component.

### 10.4 Theming

- `ThemeTokens`: semantic colours, radii, spacing, typography scale, density,
  motion durations, elevation; mapped onto gpui-kit's theme once.
- Built-in themes ported as token tables (Gunmetal is the default, as for new
  installs of the current client; plus dark, midnight, light, neon-glow);
  custom theme import compatible with the current client's custom theme data;
  accent contrast clamping ported with its test vectors.
- Theme, density or font-scale changes bump `theme_epoch`.

### 10.5 i18n

- Fluent catalogs (`fluent-bundle`), English only today, one file per feature
  area under `owncord-ui/i18n/en/`.
- `build.rs` generates a typed key enum; components accept `Text` (key plus
  arguments) for UI text and `UserText` for user content, so "no literal UI
  strings" is type-enforced.
- Dates, times and numbers use the system region from `owncord-platform`.
  Until that lands, the list (UI-06) shows 24-hour times, ISO dates in
  group headers and English day names in day dividers
  (`owncord-viewmodel::time`).

### 10.6 Settings

- `SettingsStore` in `owncord-client` is authoritative: tokio side, one `watch`
  per key group, persisted through `owncord-persist`. The GPUI `Settings`
  entity is a mirror; edits go through `ClientHandle`.
- One `SettingsRegistry` declares every setting once: key, type, default,
  group, validation and search keywords. A per-server, per-account or
  per-channel setting adds its scope when the first one exists.
- Tokio-side consumers (notification policy, external-content consent,
  `ImageStore` autoplay and data saver, push-to-talk, streamer-mode redaction,
  updater) read their key group's `watch`. Consent and streamer-mode gates sit
  in the client data layer, so no view can bypass them.
- The registry holds no screen text. `feat-settings` writes each row once
  (key, label and note, `pages::Setting`), and the page draws from the same
  lists the settings search reads; a test fails on a key with no row that is
  not named as state without one (D-448).

### 10.7 Keyboard and actions

- In-app shortcuts are GPUI actions with key contexts (`Composer`,
  `MessageList`, `ChannelTree`, `Global`); a `KeybindCatalog` keeps ids
  compatible with the current client's catalog.
- Global shortcuts (push-to-talk, mute, deafen) go through platform backends:
  polling on Windows and X11, the GlobalShortcuts portal on Wayland.
- Every action is reachable by keyboard; a focus-order test covers each screen.

### 10.8 Feature organisation

```
app/features/feat-chat/
  src/lib.rs        register(registry, keymap)
  src/routes.rs     destinations this feature owns
  src/actions.rs    GPUI actions and handlers (call ClientHandle)
  src/views/        screens; no business logic
  tests/            GPUI interaction tests with fake view models
```

Business rules live in `owncord-core` and `owncord-client`; views are thin.
Features never import each other.

### 10.9 Design decisions (look, not structure)

Decided screens are in [`design.md`](design.md) (UI-01 to UI-34): sign-in and
saved servers, two-factor step, certificate prompts, icons (Lucide), fonts
(Inter and JetBrains Mono, bundled), times and dates, loading, empty and
offline states, server tab overflow, the search field, narrow-window folding,
voice panel, DM tabs, member list and user bar; and for phase 2 the settings
window, profile editing, log out, attachments, link previews, external content,
image viewer, uploads, GIFs, message actions, replies, reactions, edit and
delete, pins, autocomplete, threads, search results and filters, and the
first-run import. Still open:

1. Palettes of the built-in themes beyond Gunmetal, density levels, radii,
   elevation, motion.
2. Window chrome details: Windows snap layouts, Linux resize edges and Wayland
   vs X11 behaviour of the custom top bar; fallback to OS decorations behind a
   setting.
3. Message presentation details: compact vs cosy, avatar size, hover toolbar.
4. Video grid and stage layouts, screen-share viewer, pop-outs.
5. Voice identity key-change screens (E2E-2).
6. Colour emoji rendering (O-09).

Design work produces a token file and screen specs that `owncord-ui` consumes;
golden screenshots document each accepted option.

---

## 11. Persistence

### 11.1 What is stored where

| Data | Location | Format | Protection |
| --- | --- | --- | --- |
| Tokens, remembered passwords, identity private keys, outbox sealing keys | OS keychain, service `com.owncord.native` | keychain entries | OS; read-back verified |
| Settings (global, per server, per account, per channel), window state, keybinds | `<config>/settings.json` | versioned JSON | owner-only; no secrets |
| Server profiles, and what removed ones left (KEY-6) | `<config>/profiles.json` | versioned JSON | owner-only |
| The user's own themes, and which one is on | `<config>/themes.json` | versioned JSON | owner-only; colours only (D-352) |
| The games the user added, hid or renamed, and the ones seen on this computer | `<config>/games.json` | versioned JSON | owner-only; never sent, a server gets the one name shown |
| Background pictures of those themes | `<data>/themes/<id>.jpg` | JPEG, made by the app | owner-only; what no theme names is deleted |
| Call volume per person, per server | `<config>/peer_volumes.json` | versioned JSON | owner-only |
| TLS pins and renewal records | `<data>/pins.json` | versioned JSON | owner-only; TLS-12 |
| Secrets without a keychain, once chosen (D-486) | `<data>/sign-ins/` | one sealed file each, and their key | owner-only; KEY-4 |
| Identity pins | `<data>/identity_pins.json` | versioned JSON | owner-only |
| Updater state (highest accepted version and sequence, channel, install id) | `<data>/update_state.json` | versioned JSON, atomic | owner-only; **not disposable**: a corrupt file means "refuse to update and say why" |
| Warm-start snapshot (channel tree, read state, last navigation; no message bodies) | `<data>/accounts/<server-key-hash>/<userId>/snapshot.json` | versioned JSON, disposable | owner-only (O-08) |
| Drafts and outbox | `<data>/accounts/<server-key-hash>/<userId>/outbox.sealed` | versioned, sealed | owner-only; AES-256-GCM (11.3) |
| Image and attachment cache | `<cache>/accounts/<server-key-hash>/<userId>/blobs/` | content-addressed files | owner-only, size-capped (256 MB default), wiped on sign-out/forget |
| Videos opened in another app | `<cache>/accounts/<server-key-hash>/<userId>/opened/` | files, the newest few | owner-only, wiped with the cached images and on sign-out/forget |
| Custom theme backgrounds | `<data>/themes/` | files | owner-only |
| Where unfinished saves lie (D-155) | `<data>/parts/` | one path each | owner-only, gone with the part file |
| Logs, crash records | `<data>/logs/` | rolling text | owner-only, redacted |
| The run in progress and its native crash (D-353) | `<data>/logs/run.json`, `<data>/logs/crash.txt` | JSON, one line | owner-only, no names |

Directories come from `directories` (`%APPDATA%\OwnCordNative`,
`%LOCALAPPDATA%\OwnCordNative`, XDG dirs with `owncord-native`). None are
shared with the current client. Nothing is keyed by server
alone except pins and call volumes.

### 11.2 Writes and migrations

- Documents are written through the persist writer: `tempfile` in the same
  directory, `fsync`, rename, directory `fsync` on Linux; one writer process
  (single-instance lock). Four writers make their own atomic write, each safe
  and ordered by itself: the picture cache (`owncord-persist/src/files/blobs.rs`,
  its own lock), the unsent messages and the warm-start snapshot
  (`owncord-client/src/unsent.rs` and `warm.rs`, their own save order) and the
  graphics card mark (`owncord-client/src/graphics.rs`, written before the
  writer exists).
- JSON documents carry `version`; migrations are ordered pure functions with
  tests from real old files. A newer document is opened read-only and the user
  is told. Unknown keys are preserved.
- The warm-start snapshot is disposable: newer or corrupt means move aside
  and rebuild from the server. Unreadable outbox entries are reported.
- Debounced writes: settings 500 ms; snapshot at most every 30 s and on exit.

### 11.3 Encryption at rest

- Secrets: keychain only (KEY-1..4).
- Drafts and outbox text: sealed with AES-256-GCM under a random per-(server,
  account) key in the keychain; no keychain, no persisted drafts or outbox.
- No message bodies are stored on disk (O-08); history is memory-only, as in
  the current client. SQLite returns only when local search or an offline
  cache is scoped.
- No SQLCipher (second crypto stack).

### 11.4 Data from the current client

A one-time, read-only import may copy server profiles, TLS pins and selected
settings. It never reads or writes the current client's keychain entries and
never copies its identity key (O-03).

Built (`owncord-client::import`, D-180, D-181): saved servers, certificate pins
with their renewal records, and voice peer pins, merged into the live stores
with entries already here kept. An imported server asks for its password once.
The sign-in screen offers it once (UI-34, D-182). Preferences that have a
setting in the registry (theme, font size, density, time and date format,
reduced motion, voice volumes, notification switches) come with the same
import (D-183) and fill only settings the user has not set here; microphone,
speaker and camera choices stay behind.

---

## 12. Testing and review architecture

| Layer | Tool | Runs |
| --- | --- | --- |
| Unit | `cargo nextest`, tokio paused time for every timer | every PR, both OS |
| Property | `proptest` (addresses, envelopes, markup, seq handling, delta merge vs unmerged, backoff bounds, pin store model) | PR (256 cases), nightly (10k) |
| Concurrency | `loom` for the mailbox and the accumulator; fake-server interleaving tests | every PR |
| Protocol contract | Fixture replay (decode, type flips, c2s key sets, coverage meter) | every PR |
| Session | Scripted fake server through the real session: fresh connect, resume, replay with stalled reducer (500 sequenced frames, socket cut, every seq applied once; once with `replay_source: "buffer"` and once with `"none"` and a lower server seq), cseq gap and first cseq, `SERVER_BUSY`, `server_restart`, self-replace, auth failure, epoch refusal, wake, half-open, oversize frames, focus during reconnect, outbox across resync, teardown during in-flight `voice_token` | every PR |
| Integration | Real OwnCord server built at the pinned commit, one per test (`owncord-realserver-tests`, `scripts/realserver.sh`, D-32): TLS pin flow, sign-in with TOTP, fan-out, resume after a cut, call ownership across devices, teardown with an in-flight `voice_token`, a used account and the recorded shapes the fake is held to (D-262) | PR (Linux); nightly three passes at the pin plus one against OwnCord `dev` head |
| Voice | E2EE golden vectors (PR); local LiveKit join with synthetic audio (path-filtered); interop with the current client and call-move between the two clients, both ways, Linux and Windows (`tests/interop`, `.github/workflows/interop.yml`, D-58: path-filtered PR, nightly, manual gate) | as listed |
| UI | `#[gpui::test]`: wiring, keyboard paths, layout bounds at 3 sizes, list virtualisation counters, VisiblePanes derivation | every PR |
| Visual | Golden screenshots on lavapipe, perceptual diff | off until the first release (D-461) |
| Fuzz | markup, server frames, pictures, deep links (`crates/owncord-text/fuzz`, `fuzz/`; D-461) | PR corpus replay (markup); nightly |
| Mutation | `cargo-mutants` sharded, score ratchets | off until the first release (D-461) |
| Perf and memory | the scroll benchmark (`owncord-bench`, perf.yml); `scripts/measure.sh` and `measure.ps1` (B1, B2, B7 on a release build, 10 min) | scroll gate on PRs that touch what it measures (D-460); nightly release-build measurements on Linux and Windows runners (software rendering, trend only); release manual |

CI: one aggregator check `ci-ok` requires fmt, clippy and tests on Linux and
Windows, cargo-deny, hygiene (xtask checks, the protocol copy, workflow
lint), secret scan, and the performance
gate and voice interop when their paths changed (D-460). Expected PR wall clock: about 9 min with warm caches, about 16
without (D-400). Coverage floors, the duplication baseline, the quarantine
list, the mutants score and the minimum Rust version job are off until the
first release (D-461).

Review roles, each with an explicit approval line: architecture, concurrency,
security, voice, protocol, performance, design and UX. The independent reviewer
did not write the code, reads tests first and confirms a regression test fails
without the fix.

Definition of done: pre-flight posted (affected files, state mutations, exactly
two edge cases) and those cases tested; unit, property (parsers), contract,
integration, UI interaction and layout tests as applicable; budgets respected
with numbers for hot paths; input limits stated and tested; a gotchas entry
for every surprise; a decision entry for design choices; the new `docs/parity.md` texts
in the PR; no new untracked `#[allow]`/TODO; review findings fixed.

---

## 13. Build, release and update

- **Identity.** App id `com.owncord.native` everywhere (binary
  `owncord-native`, AppUserModelID, desktop id and Wayland `app_id`, keychain
  service, single-instance names, autostart). Display name "OwnCord (Native)"
  during the transition. Deep-link scheme `owncord-next://`; taking over
  `owncord://` is an explicit, reversible user action at cutover.
- **CI.** One Linux job for clippy then tests, two Windows jobs side by side
  (D-400); `rust-cache` saved only from `main`; libwebrtc archive cached by
  tag and SHA-256 and verified on restore;
  voice job path-filtered; nightly runs voice on both OS, advisories against an
  unlocked lockfile, packaging smoke and the update rehearsal.
- **Supply chain.** Actions pinned by SHA with `permissions: {}`; tools from
  checksum-verified tarballs; Dependabot weekly with a cooldown (GPUI, gpui-kit
  and LiveKit bumped by hand); `cargo auditable` builds; CycloneDX SBOM plus a
  notice for the C/C++ inside libwebrtc; build provenance attestations.
- **Packaging (D-364).** Our own scripts in `packaging/`: a per-user NSIS
  installer on Windows; `.deb` and AppImage on Linux built on the oldest
  supported distribution; the AppImage bundles no Wayland, Mesa, Vulkan or GL
  libraries. Flatpak, a signed apt repository and update mirror hosts are
  phase 5 work.
- **Updater (UPD-1..6, D-362).** Our own updater on `minisign-verify`:
  - signed `update-manifest.json` per channel with `version`, `sequence`,
    `expires`, `min_supported_version`, `protocol_epoch`, per-target URL, size,
    SHA-256; each artifact signed with version and target bound;
  - checks in order: manifest signature (compiled-in key list, a key distinct
    from all other OwnCord keys), channel, expiry, strictly newer version and
    non-decreasing sequence (from `update_state.json`), size, hash and artifact
    signature, then handoff (NSIS passive; atomic AppImage replace; deb per
    O-13);
  - **epoch warning**: an update of another epoch is offered with the names of
    the saved servers whose `last_known_epoch` (from `server-info`, with its
    date) is not that one (UI-192); an unknown epoch counts as "not there yet";
  - background checks are a setting with a first-run disclosure, because they
    contact GitHub (O-12);
  - staged rollout percentages are phase 5 work.
- **Signing.** Build and sign are separate jobs; the build job has no secrets;
  secrets only in a `release` environment restricted to `v*` tags with a
  required reviewer. Authenticode per O-11; minisign on every asset; signed
  tags.
- **Reproducibility.** Gate on the Linux binary only.

---

## 14. Phased roadmap

Each phase exits only with its gates green and `docs/parity.md` updated.

### Week 1: probes (throwaway, in parallel with phase 0)

Two questions decide go or stop, so they are answered first, with throwaway
code outside the workspace crates:

- **IME probe:** a minimal GPUI window with a gpui-kit input; Chinese and
  Japanese IME compose and commit on Windows, Linux X11 (IBus and Fcitx5) and
  Linux Wayland. Result and any workaround recorded in `docs/spike-results.md`.
- **E2EE voice interop probe:** a minimal Rust program on `livekit =0.13.0`
  joins a voice channel next to a current-client user, with the E2EE key
  exchange ported in its simplest form; both hear each other with no key
  errors, on Linux and Windows.

A failure without a clear fix upstream stops the spike before the scaffolding
is built.

### Phase 0: foundation (days)

Workspace skeleton per section 2, `rust-toolchain.toml`, `deny.toml`,
`clippy.toml`, nextest profiles, xtask checks, hardened CI with `ci-ok`,
`owncord-testutil`, `docs/parity.md`, PR template (pre-flight and
new-dependency checklist), tracing initialisation with LiveKit/libwebrtc target
caps. A **link probe** job links gpui-kit, livekit and rustls with aws-lc-rs
on Windows (`+crt-static`) and Linux, and reports whether `ring` and a
second reqwest/tokio-tungstenite reach the tree. Exit: CI green on both OS;
link probe green or the D-05 fallback taken.

### Step 1: the first vertical slice (spike weeks 1-2)

| Crate | Delivers | Tests |
| --- | --- | --- |
| `owncord-proto` | Generator plus uniqueness checks; id newtypes; `Envelope<'a>`; payloads for `auth`, `auth_ok`, `auth_error`, `ready` (subset), `chat_message`, `chat_send`, `chat_send_ok`, `channel_focus`, `error`, `ping`/`pong`, `server_restart`, login and TOTP REST; vendored epoch-2 fixtures | Fixture decode, c2s key sets, type flips, coverage baseline, redacted `Debug` |
| `owncord-text` | Plain-text sanitiser; `RichText` AST types (frozen) | Property tests |
| `owncord-voice-api` | Trait and types (frozen), `FakeVoiceEngine` | Router tests in client |
| `owncord-transport` | `ServerAddr`, provider install, pin verifier with `PendingCert`, `Transport` (REST per TLS-9/10/11 and NET-3/7, split WS reader/writer), typed errors | rcgen TLS server suite (section 7.8) |
| `owncord-persist` | Paths, atomic writer with stop message, versioned documents, pin file | Crash between write and rename, corrupt file, permissions |
| `owncord-platform` | Keychain stores with timeouts, owner-only permissions | Real backend read-back on both OS |
| `owncord-core` | `ServerSession` per section 4.5 (seq epochs, applied watermark, split socket, cseq, liveness and wake, backoff, `SERVER_BUSY`, `server_restart`, attempt-scoped terminals, pause on certificate), reducers for channels and messages, `Delta` with merge table, outbox, subscriptions | The session suite in section 12; the two step-1 edge cases below |
| `owncord-client` | `Client`, `ClientHandle` (sign in, connect, navigate, send), `SettingsStore` (minimal), `VoiceOrchestrator` skeleton with call ownership, teardown per 3.5 | Canary secrets; real-server scenarios: login, TOTP, fan-out, resume after TCP drop; teardown with an in-flight `voice_token` |
| `owncord-bridge` | Runtime global, `spawn_tokio`, `EventPump`, `Mailbox`, shutdown sequencing | Cancellation on drop, ordered shutdown with watchdog, loom model of the mailbox, pump never splits an event group |
| `owncord-viewmodel` | `ServerList`, `ChannelTree`, `MessageWindow`, `Navigator`, `VisiblePanes` (frozen) | Delta application, VisiblePanes derivation |
| `owncord-ui` | Minimal kit facade, theme token type with Gunmetal, `Text`, `OverlayHost` | Interaction tests |
| `feat-connect`, `feat-chat` | Sign-in, certificate prompt, option-D shell skeleton, channel tree, plain-text message list on `ListState`, composer | Keyboard path, layout at 3 sizes |
| `owncord-app` | `main`, process setup, window, shell, measurement hooks | Idle frame counter test |

Step-1 edge cases (pre-flight):

1. A network drop in the middle of a resume: the client retries with backoff,
   and the message list shows no gap and no duplicate.
2. The current client and this client are signed in as the same user: both stay
   connected; joining voice in one moves the call, and the other shows "in a
   call on another device" and does not rejoin.

Exit: green on both OS; first numbers for B1, B2, B7 in
`docs/spike-results.md`; interfaces frozen.

### Phase 1: spike pass marks (spike weeks 2-4), lanes in parallel

Lanes build against frozen interfaces; changing one is a small separate PR
reviewed for architecture before lane work uses it.

| Lane | Owns | Builds against | Spike deliverable |
| --- | --- | --- | --- |
| A Voice engine | `owncord-voice`, `owncord-crypto`, `tests/interop` | `owncord-voice-api`, transport's LiveKit clients, E2EE golden vectors | E2EE audio call with a current-client user on both OS; call move between the two clients |
| B Message list | `MessageList`, `RichTextElement`, `feat-chat` list views, `owncord-bench` | `MessageWindow` API, `RichText` AST, `ImageStore` API | 10k scroll meets B5; anchoring and prepend tests |
| C Composer and IME | `ComposerEditor`, `feat-chat` composer | `ComposerDrafts`, `ChatActions::send_message` (returns `SendRejected`), `message_too_long` | CJK IME composes and sends on Windows, X11 and Wayland |
| D Platform integration | `owncord-platform`, `owncord-desktop`, `owncord-app` wiring | Adapter traits, `PlatformEvent`, `Navigator` | Single instance, deep links, tray, notifications with click-through |
| E Markup and content | `owncord-text` parser, link policy | `RichText` AST, shared corpus | Parser parity on the corpus, fuzz target |
| F Protocol and state breadth | payloads, reducers | `Delta` types, handling table (5.5) | Coverage meter rising; members, read state, typing, presence |
| G Test infrastructure | `owncord-testserver`, `owncord-realserver-tests`, nightly workflows | none | Real-server suite and nightly jobs |
| H Design | tokens and screen specs | `ThemeTokens`, option D | Gunmetal tokens and option-D specs |

Exit gate (go/stop): the spike pass marks (IME, voice interop, scroll, idle RAM
and cold start below the current client on the same PC); results and a
recommendation in `docs/spike-results.md`.

### Phase 2: core parity

Rich text complete, image pipeline and disk cache, DMs with tabs and the Direct
popup, threads in the side panel, read state and unread, reactions, replies,
pins, edits/deletes, mentions and autocomplete, typing, presence and idle,
notifications and badge, settings registry and core tabs, themes, i18n check,
warm-start snapshot, uploads and downloads. Exit: daily text chat use; B1..B7,
B11, B13 met on reference machines.

### Phase 3: voice and video parity

Voice panel complete, camera, screen share with pickers, app audio and music
share, video grid and pop-outs (path B), push-to-talk and global keys, device
management, voice moderation, stats, DM calls with ring. Exit: voice checklist
on both OS; B8 and B10 met; nightly interop green for 14 days.

### Phase 4: breadth parity

Forums, polls, moderation, safety, reports, invites, member management,
profiles, search, quick switcher, media gallery, GIF picker, stickers, streamer
mode, game and music activity, all settings tabs, diagnostics, logs and support
bundle. Exit: `docs/parity.md` complete except decided exclusions.

### Phase 5: release readiness

Packaging, updater with rehearsal, signing, staged rollout, mirror hosts,
signed apt repository, Flatpak, import from the current client, decode
isolation if needed, video path A or C if measurements and upstream APIs allow,
soak and release perf gates, beta channel. Exit: beta release; GA after a beta
period with no open crash-class defects.

---

## 15. Decisions

### 15.1 Decisions log

New decisions are files, one each: `docs/decisions/D-NNN.md`. The rows below
are edited in place; no new rows are added.

| ID | Decision | Reason |
| --- | --- | --- |
| D-01 | `gpui =0.3.0` and `gpui_platform =0.3.0` from crates.io, used through `gpui-kit =1.0.0` (`default-features = false`); `gpui` may be a direct dependency of `app/` crates only at the same exact version (xtask check) | Maintained, native, GPU rendering; exact pins because both are pre-stable |
| D-02 | No crate under `crates/` depends on GPUI | Headless, testable core |
| D-03 | One transport crate owns every network connection | Pinning and limits applied once |
| D-04 | One thin platform crate owns all `unsafe` and OS API crates; safe OS-feature logic lives in `owncord-desktop` | Small audited surface without trapping logic in it |
| D-05 | rustls with aws-lc-rs, installed once; the rustls `ring` feature banned. Fallback if the link probe fails: ring for TLS only, RustCrypto for E2EE | rustls default; ring's provider is deprecated and its ECDH key is single-use |
| D-06 | `reqwest =0.13.x` with `rustls-no-provider`, `tokio-tungstenite =0.30.0` | Current lines; we install the provider |
| D-07 | `livekit =0.13.0` (patched for stereo since D-291); fallback to the current client's pinned version and patch if interop fails | Newest SDK with E2EE fixes |
| D-08 | Bounded channels everywhere; reducer-to-UI is a non-blocking accumulator; mailboxes only for media-rate signals | Bounded memory; the socket is never paused |
| D-09 | Own tokio-GPUI bridge crate | No published bridge supports gpui 0.3 |
| D-10 | Authoritative state on the tokio side; deltas carry `Arc` rows and a revision | No UI-thread parsing; no reads of newer state |
| D-11 | Own markup parser (port of the current client's grammar) | The chat grammar is not CommonMark |
| D-12 | Payload structs hand-written, verified by fixtures | The schema carries types, not shapes |
| D-13 | `VoiceEngine` trait and types in `owncord-voice-api`; only `owncord-app` links `owncord-voice` | libwebrtc stays out of client, UI and feature builds and tests |
| D-14 | Video path B with explicit image release; path A only through an upstream GPUI API | Works on stock GPUI; the one renderer patch we carry is for the graphics card choice (D-284) |
| D-15 | Windows camera library chosen in the voice lane by a short spike | No measured basis yet |
| D-16 | `keyring-core =1.1.0` with per-OS store crates; service `com.owncord.native` | Real backend guaranteed at compile time |
| D-17 | No database in v1: versioned JSON documents for settings, profiles, pins, updater state and the structure-only warm snapshot; one sealed file for drafts and outbox | O-08 |
| D-18 | Images fetched and decoded by `ImageStore` with format-specific decoders; GPUI never fetches | TLS-8 and limits apply; GPUI's `image` features cannot be narrowed |
| D-19 | Notifications through own adapters (D-40); tray via `ksni` on Linux and `tray-icon` (`default-features = false`) on Windows (G-263); global keys via `global-hotkey` (Windows, X11) and the portal (Wayland) | Maintained; no GTK |
| D-20 | `tracing` everywhere; `tracing-appender` non-blocking lossy writer; LiveKit/libwebrtc `log` bridged and capped at `warn` | One facade; tokens in signal URLs |
| D-21 | Fluent catalogs with generated typed keys | Literal UI text impossible by type |
| D-22 | Pinned toolchain for the app; MSRV checked for `crates/` library crates | GPUI tracks latest stable |
| D-23 | One pinned OwnCord commit for schema, fixtures and `owncord-parse` | One bump, one review |
| D-24 | cargo-packager for installers, own minisign updater, GitHub Releases manifest | Known trust model and formats |
| D-25 | GPUI's optional git patches not adopted unless we hit the bug | No git dependencies without need |
| D-26 | Side-by-side identity (`com.owncord.native`, `owncord-next://`) | Never break the current client's registrations |
| D-27 | Main window layout = option D (maintainer decision, 2026-12-16): one merged top bar; channel tree with voice participants under their channel and a speaking ring; voice panel above the user bar with no participant tiles; member list on the right; DM tabs and a Direct button at the bottom right opening DM conversations beside the main channel | Closest to what users run today, call controls next to the channel list, one bar saves height |
| D-28 | Libraries adopted instead of own code: `interprocess` (single-instance IPC), `quick_cache` with a weigher and pinning (image caches), `tempfile` (atomic writes), `tracing-appender` (log queue), `syntect` with a backtrack limit and size cap (highlighting), `emojis` (emoji data), `qrcode` (TOTP setup), `directories` (paths), `rtrb` (audio rings), `loom` (concurrency tests) | Maintained libraries; own code stays where none fits: the bridge (D-09), markup parser (D-11), updater (D-24) |
| D-29 | Per-sign-in `SessionId` and synchronous gate-first teardown; call ownership with `VoiceOwner` | Late data and calls can never cross sign-ins or devices |
| D-30 | The `last_seq` sent on resume is the applied watermark; a full resync starts a new seq epoch | Every sequenced frame is applied exactly once |
| D-31 | Focus, thread slot, read marking and notification suppression are derived in core from `VisiblePanes` only | One owner for server subscriptions in a multi-pane layout |
| D-32 | Real-server scenarios run the OwnCord server built with `go build` at the pinned commit as a process per test (and a `livekit-server` per voice test, version and digest from the server's Dockerfile), with an own test-only `TcpRelay` in `owncord-transport` instead of Docker and toxiproxy | No daemon or proxy service to run; tests stay independent and parallel; the relay must also hold server bytes so a `voice_token` is in flight on demand, and connection-opening code stays in the transport crate (D-03) |
| D-33 | Window chrome is gpui-kit's `TitleBar` and `WindowBorder` with client-side decorations; the option-D top bar (server tabs, search, window buttons) is the title bar's content | Library over own chrome code; one top bar instead of a system title bar plus an app bar |
| D-34 | `DestinationRegistry` (section 10.2) is our own small type in `owncord-ui`: a feature registers a view builder per `RouteKind`, the app shell builds and caches the view for the current route | No maintained crate offers this; it is a map of closures and keeps features from naming each other |
| D-35 | Until the Fluent catalogs land (D-21, section 10.5), UI text is the typed English key table `owncord_ui::Text` (key plus named arguments) | Same call-site surface as the generated Fluent keys, so the switch changes one module; no literal UI strings in features meanwhile |
| D-36 | App-lifetime GPUI tasks and subscriptions (session pump, state watchers) are held in an `AppTasks` global, never in a detached waiting task | A detached task that never wakes is dropped with what it holds (G-125) |
| D-37 | `owncord-voice` has an `UnavailableEngine` that refuses every join and holds its output channel open; it is the engine until the LiveKit engine is wired in the app | The client and app run and are measured without media code; nothing reports a call that cannot happen |
| D-38 | The sign-in sequence (password, TOTP step, certificate pin, sign-out barrier, retry) lives in `owncord-client::flow` as `SignInFlow`; the keychain token is written only after `connect` returns Ok, and failures map to a closed `FailureKind` the UI words | Headless and testable without GPUI; one place decides when a token is kept |
| D-39 | `owncord-viewmodel` feature `fixtures` provides a sample session (channels, people, messages, voice participants) for interaction tests, screenshots and the measurement example only | One shared sample instead of per-test copies; never enabled in the shipped binary |
| D-40 | Notifications through own adapters in `owncord-platform`, not GPUI's API: Linux one zbus connection to `org.freedesktop.Notifications` (`replaces_id`, signals on the same connection, body-markup escaping); Windows WinRT toasts with protocol activation on a worker thread. The notices of a server go when its session ends or it is removed; on Windows each server has a toast group of its own, so those of an earlier run go too | GPUI's Linux path holds a thread per notice and cannot replace or withdraw; its Windows click works only while the process runs (G-262); the current client met the same limits |
| D-41 | Single instance: a process-lifetime lock taken in `main` before anything else (Linux `flock` in a 0700 runtime dir, Windows named mutex per user SID) and a separate channel (tokio Unix socket 0600 / named pipe with a per-user DACL; `interprocess` from D-28 not needed) with peer checks and a 4 KiB versioned frame | The lock outlives the listener and works before the runtime; the channel is local, per user and bounded (DL-4) |
| D-42 | With a live tray and Close to tray on (the default, D-185), closing the main window closes it and keeps the process; Open, a link or a click builds a new main window; without a tray, closing the last window quits | GPUI cannot hide windows (G-260); matches the current client's default "minimize to tray" |
| D-43 | The app reaches OS adapters only through `owncord-client::platform` (re-exported `owncord-desktop` types and `owncord-platform` constructors) | Keeps the section 2.4 table: the app depends on `owncord-client`, not on L1/L2 crates |
| D-44 | The notification policy ports the current client's rules unchanged: three live sources (`chat_message`, `channel_activity`, `mention_count` rises with a 3 s match window), gates in its order (ignored sender, Suppress @everyone, viewing, level and mute, Do Not Disturb and focus plan, 5 s per-channel coalescing that a mention bypasses), and its notice text | Parity; an earlier draft's 2 s / 5-per-10 s throttles had no source in the current client and would have dropped alerts it shows |
| D-50 | Offers are wrapped for and opened from an `owncord_crypto::VerifiedPeer`, which only `verify_announce` makes; `unwrap` takes a minimum layout per peer (v3 from a peer that announced `bound_offers`) | No offer can be opened with a key that did not verify as its claimed sender's; an unbound offer cannot be relayed back to its maker |
| D-51 | Each `VoiceDirective::Connect` carries `CallSecurity` (user id, identity key as PKCS#8 secret, the server's `PinBook`); the client checks it against the session (key parses, matches the `auth` key, same user; else `VoiceIdentity`) and refuses joins (`VoiceNotReady`) until it is set. `PinBook` is a trait in `owncord-voice-api` the client implements over `identity_pins.json` (reads from memory, compare-and-swap writes, disk write behind; `PinsChanged` tells the engine of outside edits) | Engine stays free of keychain and persistence (layering); no call ever starts without its identity, so nothing is joined that cannot be encrypted (E2E-5) |
| D-52 | Core keeps the latest `voice_e2ee_announce` per peer of this user's voice channel and hands them over on a resync, each announce without its own identity key filled with the member's published one (and signalled again when that key changes); a call signal the engine refuses as busy is owed to the held call and rebuilt by a resync the orchestrator asks core for (`SessionCommand::VoiceResync`), and any other refused directive is kept in order and handed over first; call frames (`VoiceFrame`) are queued by the orchestrator only for the call it holds, under its lock, and written only to an open socket, never queued | Neither a full voice queue nor a busy engine loses a peer key; a frame needs no separate command to be written, and never reaches a socket after its call's `voice_leave` (keys are recomputed after a resume, section 9.4) |
| D-53 | The identity key is created on first use and stored as base64 PKCS#8; a stored key that does not parse is never replaced (voice stays off for that account). Peer pins are a versioned `identity_pins.json` document (`peers` map of the current client's pin set text per `{host}:{userId}`), read from memory and written behind by one task; an unreadable file fails closed. One server takes at most 2,048 of the file's 16,384 peers. A join without call security loads the key again when the last load failed, and says which it was (keyring, damaged key) | A silent new key would show the device to every peer as new; a lost pin file would make every peer a first sight again. Same pin text keeps the O-03 import a copy |
| D-54 | One pair of LiveKit signalling clients serves every server: registered once at start only if no other client was registered first (`register_livekit_clients`), checked before every join (`livekit_clients_ready`), the pin looked up per URL host key at each connect; hand-written in `owncord-transport` because livekit-net 0.2.0's own clients cannot take a per-host pin verifier | TLS-1 and TLS-7 hold for voice with no change to the SDK; a pin change needs no re-registration |
| D-55 | The E2EE key-holder machine (`owncord-voice::e2ee::E2eeMachine`) is pure and synchronous: `handle(now, Input) -> Vec<Action>`, time passed in, timers read through `next_deadline`, keys through a `KeySource` trait. The lowest id of roster, verified announcers and self becomes the holder, re-derived on every roster change (promotion only after a full roster; a snapshot drops announcers not in it); a holder stands down only for a lower id whose announce verified, or whose offer it accepts, since the roster also lists members the server is keeping a place for (amended with D-257); offers are queued per peer and wrapped at send time under one paced budget (60 per 1.1 s); a peer whose announce does not verify, is blocked or whose pins cannot be read or written loses its key at once, which counts as a keyed peer leaving (retired, holder rotates). A rotation asked for within the switch delay of the last one runs when that delay ends, serving the peers still waiting first; a member announces again when no new key follows a keyed peer's leave, or for 6 minutes | Testable without LiveKit, a runtime or a clock; one place decides every key; a queued offer never carries a replaced key; fail closed (E2E-5) |
| D-56 | `owncord_voice::LiveKitEngine` is one task that owns all call state: the `E2eeMachine`, a copy of the slot 0/1 keys and the send slot, and the room. Directives arrive on a bounded queue (`EngineBusy` when full); joins and closes run as futures in the task's own `JoinSet`, each join with its own cancellation token fired when its call ends or the engine stops; the room sits behind an internal `RoomConnector`/`MediaRoom` trait. A room is joined only after `Secured`, with every key in place, and only when every earlier room of this client is closed. A lost room is joined again up to three times (1, 2, 4 s; the count starts again after 30 s up), a removal by the media server never. The token URL is resolved against the session's server, which the app supplies (`SessionServers`); audio goes through an `AudioIo` seam. A remote microphone track is played only when its publication is frame-encrypted with the call's scheme (`EncryptionType::Gcm`) and the SDK holds a receiver frame cryptor for it (`classify_subscription`); any other is unsubscribed and never played (E2E-5), and the SDK's frame cryptor states are passed on; both reach `AudioIo::media_event` (`MediaEvent`) and the log (failures only), never the call's outputs. | No lock across `.await`; the state handling is tested with a scripted room, no LiveKit server; no media before the room key (E2E-5); two rooms with one identity would drop each other (G-213) |
| D-57 | The audio path is `owncord_voice::audio::SystemAudio` behind the `AudioIo` seam, which grows the calls the engine needs (`start_call`, `end_call`, `attach_microphone`, `add_peer`, `remove_peer`, events). One device thread (`oc-audio`) owns the cpal host and opens, switches and closes streams, so the engine task never waits on a device. Capture opens at the device's own rate (48 kHz when offered; WASAPI shared-mode capture does not convert rates, and the current client has no resampler): the input callback mixes to mono and writes device-rate samples to an `rtrb` ring; an `oc-audio-send` thread per capture stream converts them to exact 10 ms 48 kHz frames with `rubato` 5.1 (`Fft`, fixed ratio, buffers allocated when the stream opens; a maintained crate rather than our own filter), runs the `CaptureStage` hook (APM, RNNoise and the gate later) and feeds the track's `NativeAudioSource` (queue 0). Stream errors are sorted by cpal's `ErrorKind`: underruns, overruns, a refused realtime priority and a device change are counted and logged at most once a minute; the rest close the stream, which reopens after a delay that doubles per break, and a device that breaks 5 times in a minute, or does not open, is skipped (fallback to the default, reported once, never a second stream on the device already playing) while that fallback plays, until it leaves the list and returns, the selection changes or a new call starts; with nothing playing for that direction, skipped devices are tried again after 15 s. Playout: one reader task per remote microphone track, owned by the engine, writes its own `rtrb` ring; peers, gains and deafen reach the output callback on a command ring, spent rings go back on a return ring; commands the ring has no room for (no device playing) wait on the control side, folded per track, user and deafen, and are sent first when room appears; the output callback takes the mixer with `try_lock`, which only another output callback of a device switch can hold. The microphone is published only after the room is live and secured; the engine sets the send slot again after the publish returns and only then attaches capture; the patched SDK keeps the send slot and applies it to its own cryptors, later ones too, under one lock (D-501). A failed publish is reported once (`Error(Device)`) and retried after 1, 2 and 4 s while unmuted, then on the next unmute. Mute and deafen follow the current client: deafen also mutes; a muted microphone is a muted track with its capture closed; the first unmute publishes | Section 3.1: no device callback calls libwebrtc, allocates, frees or waits on a lock another thread holds for long; the engine stays one task with no lock across `.await`; the device seam (`Backend`) lets the rings, mixer, framer and fallback be tested without an audio device; E2E-5 holds for the new track's sender (G-057) |
| D-58 | The voice interop test (`tests/interop`, crate `owncord-interop-tests`, a dev crate) runs the real stack (`owncord-client` session and voice orchestrator, `LiveKitEngine`, `register_livekit_clients` with pins) in its own program, `interop_peer`, behind a test-only `AudioIo` that publishes a known tone and records what playout decodes; Playwright, with OwnCord's own end-to-end fixtures at the pinned commit, drives the current web client and the program (stdin commands, JSON lines out) and checks both sides by frequency, not by "connected". One program per client, because the LiveKit signalling clients register once per process (G-012). `PeerFeed::tap` (feature `test-support` of `owncord-voice`) is the one seam added to production code. Cases: web holds the key and we join, we hold it and web joins, the call moves web to ours and ours to web (same account), and two of our clients over a self-signed, pinned server. The program uses the plain-loopback developer setting against the web fixtures' http server and a pinned certificate in the TLS case; the keychain is in memory, so each process is a new device. Jobs: Linux and Windows at the pin, Linux at OwnCord `dev` head (nightly and manual only). A case passes only on full analysis windows (at least half a second) on three reports or polls in a row, at the right frequency with most of the power there, from tracks the engine found encrypted, with no frame cryptor failure after the audio was established. Within a workspace build the crate turns on `owncord-voice`'s `test-support` for every member (Cargo feature unification); the feature adds only `PeerFeed::tap`. Each CI job builds a release binary that links libwebrtc, a cold cost the nightly accepts | The pass mark of the spike is two real clients decoding each other, not a signalling check; a process per client is the only way to test the registration rule; reusing OwnCord's fixtures means the web side is the shipped client, not a model of it; a tone checked by frequency fails on silence, on a wrong key and on a mixed-up peer |
| D-59 | The app runs `LiveKitEngine` over `SystemAudio` in place of `UnavailableEngine` (D-37's interim ends; app wiring, `docs/architecture-notes/voice.md`). The client keeps the session-to-server map the engine resolves token URLs against (`ServerMap`, filled from `ConnectParams::server` in the registry sections that add and tear down a session, passed in with `Client::start_with_servers`), since `owncord-voice` cannot name client types; the signalling clients are registered by `owncord_client::register_voice_signalling`, as `owncord-app` may not name the transport. `connect` loads the identity key before the session starts, waiting at most 2 s (`ClientTimings::identity`), so `auth` carries it (E2E-3); a slower keychain starts the session without it and the call security follows when the key lands. The voice peer pins are opened by `Persistence`, whose quit step flushes them before it stops the writer (amends D-110). The orchestrator keeps mute, deafen (per process) and peer volumes (per session, at most 64, least recently set evicted) and submits them right after each `Connect`, in order behind it, rather than after the engine reports the call connected; the engine starts every call muted and deafened until it has them, so a control kept back by a full engine queue leaves the call silent. An unreadable `identity_pins.json` is a `Persistence::problems` entry | A call must never start unmuted for a muted user, also when the engine queue is full: the safe default is in the engine, and no change to the frozen `VoiceDirective::Connect` is needed; a call's controls stay far below the engine's queue; one registry section per session keeps the map and the registry in step, through socket reconnects; a hung keychain must not hold a sign-in, and a missing key in `auth` only costs the published key until the next sign-in |
| D-70 | IME fixes that GPUI has not released ship as patched copies of `gpui_platform_linux =0.3.0` and `gpui-base =1.0.0` under `patches/`, used through `[patch.crates-io]` (amends D-01 and D-25): the released crate plus our change, its `.patch`, the upstream `.crate` SHA-256 in `patches/patches.toml` and a change notice in each modified file; `cargo xtask check-patches` (no unused patch, path source, licence, notices) and `patches/verify.sh` (tree = upstream + patch) guard them; a patch is dropped once upstream releases the fix | The bugs (XIM caret and Escape, popup after a window move, text-input-v3 caret, caret drawing in the input element) sit in code the app cannot reach; a fork or git dependency would pull unreleased upstream changes, a patch stays small and reviewable (G-240 to G-244) |
| D-71 | The composer is `ComposerEditor` (gpui-kit `Textarea`, 1 to 10 rows, Enter sends, Shift+Enter is a newline). Text an input method is composing is never sent: an Enter that reaches the composer while text is marked only ends the composition. Leaving a conversation keeps the shown composition as typed text (what the platforms do on focus loss) and parks it in `ComposerDrafts`; drafts parked after their session ended or their channel was removed are dropped | Matches the platforms' own commit-on-blur; GPUI cannot cancel a platform composition (G-245); nothing typed under one sign-in shows under another |
| D-80 | `RichText` carries links and spoilers as per-run overlays (`Run::link` into a link table with parent links, `Run::spoiler` group id) and quotes as a per-block depth (0..=2); list items carry the displayed marker; mentions, `#channel` names, pasted message and invite links and `:shortcode:` emoji are run kinds the renderer resolves. The parser applies the link scheme allowlist: a link it refuses keeps its source as text, as the current client shows it. One `Arc` per message; `RichText::new` admits one form per message | The current client's markup puts styled text, code and mentions inside masked links and spoilers, and lists and headings inside quotes; a run kind or a block kind cannot hold both |
| D-110 | `owncord-client::persistence` opens the data directories and one `PersistWriter` for the app, loads `pins.json` and `profiles.json` into `PinStore` and `ProfileStore`, and is the quit sequence's persist step. A store's sink encodes its document under the store's lock into a newest-bytes slot per file and wakes one forwarding task; a file that is corrupt or newer stays untouched, its store runs in memory for the run and the sign-in screen names the file; unreadable pins keep sign-in off (an empty pin store would show a changed certificate as a first use), and so does a config or data directory that can't be prepared; a cache directory that can't be is only logged. While any file waits to be written again after a failure, a lasting notice says so. A saved server keeps the user ids that signed in to it, so removing it ends its sessions and deletes those accounts' keychain entries (KEY-6 forget). Other saved files (voice identity pins, settings) take the same writer through `Persistence::disk` | Sinks never wait (bounded channels only, D-08) and a burst of changes writes each file once; TLS-12: a bad file is never replaced by an empty one |
| D-111 | Remember password and Auto connect (UI-01): `profiles.json` keeps only which account's password is remembered (`remembered`) and `auto_login`; the password lives in the keychain (`password:` entry, KEY-2). It is saved after `connect` returned `Ok` (section 3.5) and read back; a failed save is followed by a delete, so a late write cannot leave an orphan. Signing in with the box cleared forgets that account's saved password, and a newly remembered account replaces the previous one of that server. The saved password is read by the backend, never put in the form, and only for the saved username. A refused saved password is forgotten and Auto connect turned off, so no later launch sends it again; a missing entry clears the flags; a keyring that does not answer changes nothing and says so. Auto connect runs once per app run, for every server that has it (D-483) | The current client's per-profile auto-login, without its password in app files (KEY-3); a changed password must not cost a failed login per launch |
| D-120 | The orchestrator publishes the user's call as `CallStatus` (`Idle`, `Joining`, `Held` with `CallMedia`: latest engine state, last connect or key error, whether it was ever connected, round-trip time, who speaks) on a watch the app follows into the view model's `VoiceCall`, published after the state lock is released and only on change. While a call is held, a mute or deafen change also goes to the server as `voice_mute` / `voice_deafen` (`VoiceFrame::Mute` / `Deafen`; their payload structs are hand-written in `owncord-proto`, as for the other voice frames), and after a join, a roster, a socket resumed by replay or a moderator's lift the orchestrator restates the fields that differ from what the server has; own-state frames keep to the server's budget of two per kind a second (one over it waits and the latest value goes), and the user bar acts on at most two presses a second. The engine applies a moderator's mute and deafen and returns to the user's own state on the lift; while a moderator's mute holds no `voice_mute` is sent, and while a moderator's deafen holds no `voice_deafen` (voice notes, "App wiring") | The current client's behaviour (`VoiceCallbacks.ts`, `restateSelfVoiceState`, `wsHandlers.ts`, `moderatorAudioPlan`, `RateLimiter(2, 1000)`); the server refuses frames over its budget, so pacing keeps the last change from being lost; a watch holds only the newest status, so a slow UI thread never queues stale states, and the panel is derived from one value |
| D-121 | Core sends the session's whole voice roster as `DeltaKind::VoiceRosterChanged` (last write wins per session) when a `voice_state`, `voice_leave`, `voice_roster` or `ready` changes it; the view model keeps one `VoiceRoster` per session, orders participants by arrival (people who arrive together by user id), names them from the member list, lights the rings of everyone the engine reports speaking (D-250) through the new `ChannelTree::set_voice`, and lists nobody for a session with no roster | A roster is small, so the whole of it is cheaper to reason about than per-row deltas; arrival order is the current client's; a first `ready` with nobody in voice sends no roster, so a session without one must list nobody |
| D-122 | The voice panel (UI-11) shows while a call is joining or held; its timer (mm:ss, then hh:mm:ss) runs from the join click and is kept across a rejoin of the same channel; it names the call's channel from that session's channels whichever server is open; the ping shows when the engine reports a round-trip time and the call is secured. The panel and the shell redraw for a call status change only when what they show changes. A voice channel row joins unless the call is already in or joining that channel (`voiceChannelClick.ts`) | The layout D drawing keeps its four buttons; no invented numbers before a ping is measured |
| D-130 | DMs live in core: `dms::DmState` keeps one `DmRow` per open DM (peers, group name and icon, owner, the last message id, a preview cut to 200 characters, its time), replaced from `ready.dm_channels`, merged from `GET /api/v1/dms` (read while frames keep arriving, so a held DM keeps a newer last line and its live counters, and a DM closed after the read began stays closed), one summary at a time from `dm_channel_open`, removed by `dm_channel_close` (with `ChannelRemoved`, so its window, typing and counters go), and moved by live messages and an edit of the last one. A delete of the last one blanks the line and the list is read again. A `user_update` patches the person in every row. The views get the whole list, most recent first, as `DeltaKind::DmsChanged` (last write wins). A DM's unread counters are the read tracker's like a channel's, seeded from the summary; a summary for a DM already held keeps the live counters. The REST calls go through a `DmSource` (`RestDms` in production, `NoDms` for a bare connector); `open_dm` answers only after it applied a fresh `GET /dms`, read up to four times, and answers that read's error if none succeeds (G-400) | One place for counters, so the badge, notifications and read marking treat DMs and channels alike; the list is small, so whole-list deltas are simplest; names and presence stay fresher in the member list, so the DM row's copies are only a fallback |
| D-131 | DM tabs and the popup (UI-12) follow the current client's `openTabs.ts`: tabs are kept per session in the `Navigator` (switching servers keeps each server's tabs; the popup and the Direct panel close; an ended session's tabs go), newest first, at most 20 (the oldest drop). A pick opens a tab and the popup at the bottom and closes the Direct panel; a click on the shown tab minimises it; a pick behind "+N" makes that tab the newest; "Open in the main chat" moves the DM to the main pane and keeps its tab. A DM shows in one place at a time: the main pane showing it leaves the popup, and its tab opens no popup while it is there. After every group that changed the DM list or counters, a DM without a tab whose unread plus mentions rose gets one, and a DM that left the list loses its tab and popup; the first list of a session (and an empty one) only sets the baseline, so what a sign-in reports opens nothing. Read marking covers the popup: core reads the main pane and the popup each while it is at the bottom of a focused window (`VisiblePanes::dm_at_bottom`, two `ReadPanes::reading` slots); while another server is on screen, a session reads nothing. The DM list for the screens is the `DirectMessages` entity, titled by group name or the others' names | The behaviour users run today; the popup is a second place a DM is read, so it must clear its badge like the main pane does. Tabs are not saved across restarts yet (the current client keeps them per server) |
| D-132 | Group DM routes live in core beside the 1:1 ones: `DmSource` gains `create_group` (`POST /dms/group`, 201), `rename_group` (`PATCH /dms/{id}`), `add_members` (`POST .../members`), `remove_member` (`DELETE .../members/{user}`, 204), `transfer_owner` (`PUT .../owner`) and `remove_icon` (`DELETE .../icon`); leaving a group is the existing `close`. The 200 routes may answer `204 No Content`, so they answer `Option<DmSummary>` and a missing body is success: the list then catches up from the `dm_channel_open` frame (G-409). A summary that does come back is applied at once through `DomainState::apply_dm_reply`, which merges it like a `GET /dms` read and skips it when the group closed (G-407) or a `dm_channel_open` for it arrived since the request began (G-408). One `SessionCommand::GroupDm { op: GroupDmOp, .. }` carries every route and answers the group's `ChannelId` (the new one for a create). `Client` exposes `create_group_dm`, `rename_group_dm`, `add_group_members`, `remove_group_member`, `transfer_group_owner` and `remove_group_icon`; errors map to `DmError`, with `Full` for 409 `GROUP_DM_FULL` and `Rejected` for any 400 (a count, a name or a no-op the UI should have caught; it has no text of its own beyond "not accepted"). `MessageRow.group_event` carries the `group_event` block of the `group_*` row kinds as data (`GroupEvent`: target user, new name, icon removed); the words of a row belong to the views, never to the crates. The transport gains `patch_json` and `put_json`. The group icon upload is deferred to the lane that owns uploads (`remove_icon` is in) | The current client's `apiDms.ts` routes and `groupRows.ts`; the documented 204 must not read as a failure; the reply is a shortcut for the caller, the frames stay the truth, so a late reply never undoes a newer frame or a close; one command keeps the session's command set small |
| D-133 | Group DM screens (UI-12) in `feat-chat`, a port of the current client's `groupRows.ts`, `GroupDmMemberPanel.ts`, `groupMembers.ts` and `dmContextMenu.ts`. **Kind rows:** a row the server wrote from its `kind` is drawn by `views::kind_row`, one line (icon, sentence, time, and a day divider when it opens a day) instead of a message; `kind_row::group_line` words the five group kinds from the kind and `MessageRow.group_event` alone (never from `content`, never parsed: a group's name is plain text), "You" for the viewer, a target named from the DM's own people, then the member list, else "Unknown user"; another lane's kinds (pins) add arms to that one function. A kind row never joins an author group and the next message never joins it (`MessageWindow` grouping). **Member panel:** while the main pane shows a group DM the right panel (docked, or the overlay of a folded window) shows the group's people instead of the server's: the viewer first, then the others, presence, a crown on the owner, "Members: N" and Add People (offered while the server reports an owner and the group has room). The owner gets Make Group Owner and Remove From Group on every other member (right click or a "…" button), each behind a `ConfirmDialog` with the current client's words. The popup never has a panel, and a window with no right panel has none. **Menus:** a right click on a DM tab or a Chats row offers, for a group, Rename Group and Leave Group (a confirm), for a 1:1 DM Close DM (at once); the entries of features that do not exist yet (mute, pin, call, block, icon) are not drawn. **Actions:** one `ChatActions::dm_action(session, DmAction, done, cx)` carries rename, add, remove, hand on and close; `done` is called once on the UI thread with the `DmError`, and the DM list follows through the deltas, never through the answer. A refusal shows in place: in the Rename dialog or the picker, else (owner action, leave) as a one-line notice above the bottom bar with an x. **Races:** the shell keeps a guard for the open group dialog and re-reads it on every DM list change and server switch; a group that closed, a viewer who stopped owning it, or a member who left closes the dialog, and each confirm re-checks before it sends (G-411). Left out: the group icon upload and Change Group Icon (with uploads; Remove Group Icon waits for the icon itself), the popup's member panel, a member's profile popup, the mute, pin, call and block entries of the DM menu | The design rule for DM screens is "port the current client" (UI-12); one renderer for kind rows keeps the pin rows from needing a second one; the panel replaces the member list only where the people differ, so a channel keeps today's list; no dead UI; the answer of a request is only for the dialog that asked, so a late one cannot undo a newer frame |
| D-134 | The new message picker (UI-12) in `feat-chat::views::new_message`, a port of the current client's `MemberPickerModal`, `handleCreateGroupDm` and `showMemberPicker`. A "+" ("New DM") in the Direct panel's header, beside the tabs, closes the panel and opens one dialog over the shell: a search box, the server's members but the viewer (both pickers share one source and order, D-372), several picks (how many, the list and the keys are D-372's now), a group name field once two are picked (collapsed to one line and checked at 100 characters like Rename), and one button: "Create DM" for one pick, "Create Group DM (n)" for two or more, n counting the viewer. One pick calls `ChatActions::open_dm` and closes, so the popup (or the main chat in a narrow window) follows as for People's Message. Two or more call the new `ChatActions::create_group_dm(session, recipients, name, done, cx)`, whose `GroupCreated` answers `Result<ChannelId, DmError>`; a refusal shows in the dialog in the current client's words (`Refused`: "One of these people can't be added right now. A pending message request can cause this."; `RateLimited`: the usual rate-limit line; anything else: "Failed to create group DM") and keeps the picks and the name. Enter in the search or name field and the button confirm; a create in flight ignores a second confirm and further picks. **API choice:** a separate method, not a `DmAction::CreateGroup`. `dm_action` answers `Result<(), DmError>` for dialogs that act on a DM that already exists and are done when it says yes; a create answers a channel that has to be shown, and showing it is a decision of the view (is the viewer still on that server, is the window narrow), so the production code only makes the request and the picker's answer opens the group through `DirectDock::show_created`, which a test can check with a fake; folding the channel into `DmDone` would give every other action an unused value. `open_dm` is left as it is (it shows the DM inside the client code, G-400). **Races:** the picker is bound to the session it was opened for: it closes when the navigator leaves that session (a server switch, sign-out, the session ending), its confirm re-checks before it sends, and the answer of a create opens the group only while the viewer is on that session, whether or not the picker is still up (G-414). Left out: a toast for a refusal that arrives after the picker was dismissed (the group list simply has no new row) | The design rule for DM screens is "port the current client"; one picker for one intent (who is in the conversation decides DM or group); the viewer is on one server at a time, so a reply for another is only data |
| D-140 | Settings (10.6): `owncord-client::settings::registry` declares every setting once (stable key `group.name`, kind, default, group, search words; labels and notes live with the rows, D-448); the `SettingsStore` checks every change against it, keeps one `watch` per group with the group's effective values (typed watches for voice devices and the network group stay for their consumers), and hands its saved values to a sink under its lock. `settings.json` holds only values the user changed, under `global`; an entry this build cannot read (a key from a newer build, a value out of range) acts as the default and is written back untouched until that setting is changed. The persistence sink keeps the newest values and writes them 500 ms after the first change of a burst; the quit step writes what is still waiting. An unreadable or newer file is left as it is, the app runs on defaults (or the newer values) without saving, and the sign-in screen names the file. Every setting is global until a per-server, per-account or per-channel one exists | One declaration feeds validation, saving, the screens and the search index; a missing key following its default lets defaults improve; keeping unread entries means a downgrade or a hand edit never loses a setting (TLS-12 spirit); the debounce turns a slider drag into one write |
| D-141 | Settings window (UI-15): `feat-settings` draws it over the app while the navigator holds a settings tab (`RouteKind::Settings`); the app shell lays it over the current screen, and leaving for the sign-in screen closes it. The nav lists only tabs whose page works (`pages::BUILT`); a tab that is asked for but not built (the user bar opens the nav's first tab) shows the first built page. Pages change values through the client's `SettingsStore`, so a change applies at once and is saved by D-140. Device lists are read off the UI thread each time the window opens | No dead tabs while pages arrive one by one; the gear needs no knowledge of which pages are built; reading devices on open picks up a headset plugged in since |
| D-142 | Themes (Appearance tab): `owncord-ui` carries the current client's five built-in palettes (dark, neon-glow, midnight, gunmetal, light) as `ThemeTokens`, each a full set of colours with the shared spacing, radii, type and layout. `appearance.theme` picks one; `system` follows the OS light or dark mode (dark when the OS does not say), as the current client's `osPrefersDark`; an unknown value falls back to gunmetal, the new-install default. The app installs the theme at start, on every change of the Appearance group and on every OS appearance change of the main window, and redraws all windows once | The current client's palettes and names, so an imported setting means the same thing; one source (the setting) for every window; a change of an unrelated appearance setting does not reinstall the theme |
| D-143 | Saving the profile (Edit profile, data side): the text rules live in `owncord_text::profile_input` (display name collapsed and trimmed, at most 32 characters, no control, bidi or zero-width characters, at most 2 combining marks in a row; about trimmed, at most 300; banner colour `#rgb`/`#rrggbb` lower-cased; empty clears each) and return the text to send or a typed error per field. `owncord-core::profile_api` holds `ProfileSource` (`RestProfile` over `Transport::patch_json`, reply capped at 64 KiB and not read; `NoProfile` for a bare connector). `SessionCommand::UpdateProfile` adds the user's own username from their member row (never a rename; `ApiError::Unavailable` until that row is known) and calls the source off the session task. `ClientHandle::update_profile` checks every field first, so one bad field refuses the whole save with no request, then maps 403 `TIMED_OUT`, 429 and 400 to `ProfileEditError::{TimedOut, RateLimited, Rejected}`. The save writes no state itself: the server's `user_update` reaches the `MemberRow` | The current client's `AccountProfile.ts` and `nameLimits.ts`; the server's PATCH is all-or-nothing, so a pre-check keeps a mistake from costing one of the 10 saves a minute; one writer for the row (the broadcast) keeps this device and the others alike, and a save needs no reducer path of its own |
| D-144 | Edit profile screen (UI-16, Settings > Account): the fields start from the signed-in user's `MemberRow` on the active server and follow it while nothing is edited; with edits open a server change fills the fields the user has not touched and moves the baseline, so typing is never wiped and a change from another device is not sent back. Only the active server's member list counts. One save runs at a time. Values compare as the server stores them (spaces collapsed and trimmed, colour lower case, an empty colour as none), so Save sends only real changes (a cleared banner colour as `""`), is off while a field check fails or a save is out, and on success takes what it sent as the baseline; the row catches up through `user_update`. Moving to another tab or closing the window with unsaved edits asks first (Keep editing, focused, or Discard); leaving for the sign-in screen drops the edits without asking. A server banner colour that is none of the five swatches stays on offer as a sixth swatch. Avatar and banner image upload are not shown until they work | The current client's `AccountProfile.ts` flow; one writer for the row (D-143) keeps the preview honest; a reload under the user's typing would lose work, and a session that ended has nothing to save to |
| D-145 | Notifications settings: the app keeps the settings store as a global (`owncord-app::notifications`); the alert policy reads `AlertPrefs` from the Notifications group at each decision, and the taskbar badge shows zero while `notifications.unread_badge` is off (the tray keeps its count) and is redrawn on every change of the group. The Notifications tab offers only the switches whose effect exists (desktop popups, unread badge); sounds and taskbar flash join when the client plays and flashes. An on/off setting is a squared On / Off segmented control (UI-15), reached with Tab, set with Enter, Space or the arrows | The store stays the one source; reading at decision time needs no copy to keep in step; no dead switches |
| D-146 | DM privacy and blocked users (Privacy & safety, data side): `owncord-core::privacy_api` holds `PrivacySource` (`get_dm_privacy`, `set_dm_privacy`, `list_blocks`, `unblock`), `RestPrivacy` over `Transport::get`, `put_json` (new) and `delete` with replies capped at 1 MiB, and `NoPrivacy` for a bare connector. `ConnectParams.privacy_source` reaches the session as one `SessionCommand::Privacy` carrying a `PrivacyCall`, run off the session task like the profile route. `ClientHandle::{dm_privacy, set_dm_privacy, blocked_users, unblock}` return `PrivacyError::{Client, Unavailable, Rejected, RateLimited, Failed}`: 404/405 is `Unavailable` (a server without the routes; a session that is ending is `Failed`, so the page offers Retry instead of hiding), 400/403 `Rejected`, 429 `RateLimited`. The server owns every value: nothing is cached or kept in the domain, a set returns the stored values, and an unblock of someone not blocked succeeds. There is no `dm_privacy` capability to read (epoch 2 servers omit it, G-424) | The current client's `DmPrivacy.ts`, `BlockedUsers.ts`, `apiAccount.ts` and `apiDms.ts`; the server's `profile_privacy.go` and `dm_handler.go`; one owner for the values keeps this device and the others alike, and the profile route (D-143) already shows the pattern |
| D-147 | Privacy & safety tab: the page asks the server for the DM switches and the blocked list each time it shows for a session (and again after the window closes), since another device may change them. The server's answer is the only value shown: a switch change sends both values, shows the stored reply, and on refusal keeps the last confirmed value and says why; one change is out at a time. Each load carries a generation, so a late reply from an earlier visit or an earlier session is dropped. Message requests take no input while member DMs are off. A server without the privacy route (`PrivacyError::Unavailable`) gets no DM section. Unblock removes a row only once the server agrees; a blocked user who is not in the member list shows as "Unknown user" | The current client's `DmPrivacy.ts` and `BlockedUsers.ts`; no local copy to drift; no switch that a server cannot honour |
| D-148 | Keybinds tab: a read-only list of the shortcuts this client has, in the current client's groups and wording. `feat_settings::keybinds::GROUPS` names each row's GPUI actions by name (`chat::NextChannel`), so the crate needs no other feature, and the page reads their keys from the keymap at draw time: a row shows the key bound now and drops out when its action has none. Keys a view reads itself (Up in an empty message box) are fixed rows. An `owncord-app` test binds every feature's keys and fails when a row has no key, so a renamed action cannot hide a row unnoticed. Rebinding, push to talk and global mute and deafen keys come with the voice key work in phase 3 | The current client's `keybindCatalog.ts` keeps one list for the tab and the shortcuts overlay; reading the keymap instead of a copied key list means the page cannot show a key that does nothing (no dead UI) |
| D-150 | A message row holds its full attachment list and its link cards with the message version they stand for (`LinkCards`): a history row carries the message's own version (`edited_at`, else `timestamp`) even with no cards, and a `message_link_previews` frame replaces the cards only when its `content_version` is not older (plain string order; equal replaces); a newer frame with the same cards still moves the version on, without a redraw. An edit keeps the cards until the server's next frame. Frames join edits in the window's recent-change log, so a frame that races a page read is applied to what the page brings. Cards are read one by one: a malformed card is dropped, at most five, text capped at 2 KiB, `http(s)` URLs only, and an image hash that is not 64 lower-case hex drops the image | protocol.md "message_link_previews"; carrying the message version on history rows stops a frame built for the text before an edit from bringing old cards back when it races a page that already reads the edited text; the hash becomes a URL path segment |
| D-151 | `ImageStore<P>` (owncord-client) is generic over what the app draws: the app passes `prepare` (`DecodedImage` -> `Arc<RenderImage>` via `DecodedImage::into_frame`), so the byte-weighted `quick_cache` holds one copy of the pixels and the client never names GPUI. Keys are (session, source, box size); sources are built from checked parts (`ImageSource::attachment` ids of `[A-Za-z0-9_-]`, `ImageHash`). One load per key, 6 fetches per session and 16 in all, decodes on blocking threads (a few at a time, 5 s budget), failures kept until `retry` (fetch failures also until `retry_unavailable` on reconnect), a picture over the whole budget fails once (the cache has one shard, so any picture under the budget fits), `subscribe` counts completions for redraws, `end_session` drops a session's entries and cancels its loads (a late result is thrown away). Decoding is still-only for now (first frame of an animation; section 9.8) through `image::codecs` (png, zune-jpeg, gif, image-webp), header checked before decoding, output BGRA scaled down to the box | One cache instead of a decoded copy plus GPUI's; testable without GPUI; the current client's limits (section 8 "Images") |
| D-152 | `Transport::get_media` fetches only the media routes (`files`, `emoji`, `stickers`, `link-previews/images`), checked on the resolved path so `..` or an encoded dot cannot carry the bearer elsewhere. An automatic load asks for the path with a label extension (`.webp`, `.mp4`, `.mp3`); a 404 without the server's `Vary: *` mark is retried once on the canonical path, and when that serves a file the transport stops adding extensions | api.md "Media routes" and the current client's `attachmentServerFetch.ts`: request filters in front of some servers block plain media paths, and a proxy that serves media extensions itself must not break pictures |
| D-153 | Each account keeps fetched picture bytes on disk in `owncord_persist::BlobCache` (`<cache>/accounts/<server-key-hash>/<userId>/blobs`, owner-only files named `t-`/`f-` plus the hashed attachment id or `l-<hash>`, 256 MiB, least recently used first within a run and oldest write first across restarts; a blob over 16 MiB or an eighth of the cap is not kept). The folder is created by the first write, never by opening, and a session opens its cache only after it holds its profile. `ImageStore` reads the disk before fetching and writes only bytes that decoded, after the picture is shown and outside the decode budget; bytes keep their global fetch slot until written. A disk copy that no longer decodes is dropped and fetched again on retry. Every teardown closes the cache (waiting for a write under way; the files stay), so sign-out and forget remove the account folder with no writer left; forgetting a server removes its accounts' folders even with no live session; a server switch keeps them | Section 11 table (image and attachment cache); pictures come back after a restart without a fetch, and only pictures that decoded are kept |
| D-154 | Pictures in messages (UI-18): `owncord_services::Pictures` is a GPUI global holding the app's one `ImageStore<Arc<RenderImage>>` (started by the app on the tokio runtime) and a tick entity the open message list observes, so a picture that finishes redraws the rows on screen. A row lays its pictures out with `owncord-viewmodel::media_layout` (one picture fits 420 x 320 keeping its shape; 2 to 10 follow the current client's six-column mosaic; more start another block), reserving each box from the server's width and height so a row never changes height when its picture arrives. Each tile asks for the picture decoded for its box in physical pixels (a cropped mosaic tile: big enough to cover it). A failed picture is a dashed "Image unavailable" box with Retry image; a session whose badge turns Connected again retries what the server did not deliver; a session's end drops its pictures. GPU textures of pictures no longer drawn are freed by GPUI's own inactive-image budget | One decoded copy shared by every row; stable row heights keep the list's cached heights right; parity with the current client's grid |
| D-155 | File cards and downloads (UI-19): a file the user saves streams from the server (`Transport::download_media`: media routes only, canonical path, no total timeout but a stall of the request timeout between pieces fails it, at most `MAX_DOWNLOAD_BYTES` = 4 GiB) into `owncord_persist::PartFile`, a temp file next to the chosen path written in 1 MiB batches off the async threads, renamed over it only when every byte is on disk; any failure removes the part file and leaves the folder as it was. While a part file exists, a note in `<data>/parts` holds its path: the next start deletes what a run that ended badly left (`owncord_persist::clean_up`), only by such a note and only with the instance lock. The seam is `owncord_client::downloads::FileSaver` (`ClientHandle::file_saver`), so feature tests use a fake. `owncord_services::Downloads` keeps one job per (session, attachment): a second click while it runs does nothing, a failure stays on the card until the next try, a success clears it. The save dialog opens in the user's Downloads folder with `clean_file_name` (ported from the current client: no folders, control or format characters, Windows-refused characters become `_`, long names keep their extension); the card shows the cleaned name too. Saved files keep the part file's owner-only permissions. |
| D-156 | Audio clips in messages (UI-19): an attachment whose MIME type the current client plays inline (MP3, Ogg, Opus, WAV, WebM audio) gets a player row on its file card: play or pause, the time, a seek bar and a mute toggle. A click on play fetches the whole file (`ClipFetch`, an automatic load with the `.mp3` label, at most `MAX_CLIP_BYTES` = 128 MiB, as the current client also downloads the clip before it plays) and decodes it on a blocking thread into 16-bit samples at the file's own rate, at most `MAX_CLIP_SAMPLES` (almost 3 minutes of 48 kHz stereo; a longer clip is decoded while it plays, D-494): the buffer grows by half at a time up to that cap and never past it, and a failed allocation fails the clip, so a load peaks at 32 MiB of samples plus the fetched file. A parser panic on a malformed file fails the clip too (G-446). A load is a `LoadJob`: dropping it aborts the fetch and stops the decode at its next packet. Decoding uses symphonia 0.6.1 (MPL-2.0, pure Rust; Ogg, WebM, WAV and MP3 containers; Vorbis, MP3 and PCM) and opus-pure 0.2.6 (BSD-3-Clause, pure Rust) for Opus, which symphonia does not decode (G-445); both are allowed only in `owncord-client`. Playback goes through the `AudioOut` seam: the app starts `owncord_voice::audio::ClipOutput`, one 48 kHz cpal stream on the default output on its own thread, apart from any call, as the current client's audio element plays on the default output. The callback reads the clip through a `Playhead` of atomics (position, pending seek, play, mute) and stretches it to 48 kHz by linear interpolation: we wrote that ourselves because a clip played once does not need the quality of the call's FFT resampler (rubato, D-57), whose fixed block sizes do not suit seeking. One clip plays at a time (`owncord_services::Clips`): playing another stops the first and cancels its load (a late result is also dropped by its generation), and a fetch, decode or device failure shows "Can't play this file" until the next click. A clip paused or ended for 5 s closes its output, so no idle stream keeps the device awake; play opens it again from the decoded clip. A session that ends stops its clip and forgets its failures, as its pictures are dropped (D-154). The card redraws every 250 ms only while the clip plays. |
| D-157 | Video attachments (UI-19, O-05): a file the current client shows as a video (its MIME type in the same list, or a video extension when the type is missing or generic) shows as a 16:9 poster, up to 420 px wide, with a round play button, a "name · size" label and a save button at the top right. There is no frame on the poster and no length in the label: no maintained pure-Rust decoder reads H.264 or VP9, and the server makes no video thumbnail, so both wait for the OS decoders of phase 4. Play opens the video in the system's player: it downloads (`FileSaver`, the same job, progress and failure state as a download) into an `opened` folder in the account's cache, removed with the account, which keeps the 3 newest files; a copy already there whole opens at once. The copy is always named with a video extension (`files::video_extension`: the file's own when it is a video extension, else its MIME type's), so the system always picks a video player for it. |
| D-158 | Link previews from the server (UI-20): a session follows `ready.capabilities.link_previews` as `ServerPolicies::link_cards` (an `auth_ok` keeps the last answer until its `ready` says again, and a change makes every open window measure its rows again). With it on, each bare link in the text that is not in a spoiler gets the card the server built for it, matched as written or normalised the server's way (`owncord_text::embed_link`, tested against OwnCord's shared `link-url-normalisation.json`), at most five per message. A page card has a 4 px accent bar, the host the link policy shows, a title that opens the link and up to four lines of description; its thumbnail is 80 px at the right, or full width under the text when the picture is at least 320 px wide and 1.5 times as wide as tall. A YouTube link gets a title, a 16:9 still and a play button that opens the browser (O-06). Thumbnails come from the user's server through the image store. A link that is itself an image, an image-only card, and every link on a server without cards are fetched from the linked site and wait for UI-21 | The server already fetched the page once, so the viewer's computer contacts only its own server and no consent applies (the current client's `serverPreviews.ts`); the wide rule is ours, as the mockup asks for a large image "when the site gives a wide one" and a typical page picture (1200 x 630) is 1.9 times as wide as tall |
| D-159 | The external-content broker (EXT-2..EXT-4) is `owncord_transport::Broker`, ported from the current client's `Client/src-tauri/src/external_content.rs` with the same policy: https on 443 only and no credentials in the URL; every A/AAAA answer classified with the full block list (IPv4-mapped addresses unmapped, the NAT64 well-known prefix unwrapped) and one bad answer refuses the hop; a resolver that answers only the vetted host with the vetted addresses; redirects by hand, at most 3, each hop vetted again; a deadline that covers the wait for one of 6 permits, of which one partition holds at most 3 so one slow server cannot starve the others' previews, with the cache checked again once the permits are held; streaming byte caps, a process-wide in-flight byte budget and a byte-weighted LRU cache; HTML and oEmbed JSON for pages, raster types whose sniffed signature matches the declared one for images (no SVG); Open Graph through the html5ever tokenizer, fields capped. Its clients trust only the web PKI roots (`webpki-roots`), never the server pin or the system store, so previews fail on purpose behind TLS inspection or a private CA; they ignore proxy variables, resolve nothing but the vetted answer, carry no cookies and no OwnCord token, and send `facebookexternalhit/1.1`. `preview(partition, url)` returns the fields and an opaque `ImageHandle`; `image(partition, Handle or Url)` returns the bytes; the same image keeps one handle per partition. Unlike the current client, several partitions are open at once, each opened with `open_partition`; a call for a partition that is not open (never opened, or ended) is refused with `Unavailable`, so a late call never brings an ended partition back: cache entries (one shared byte budget), handles and pooled connections are keyed by partition, opening one partition never clears another, and `end_partition` drops one partition's entries, handles and connections; a generation per partition keeps a fetch that finishes after `end_partition` from being cached or minting a handle. The classifier is tested against OwnCord's own corpus (`Server/safefetch/testdata/classify_vectors.json`, copied to `crates/owncord-transport/tests/fixtures/`) | The current client shows one server per renderer and clears the broker when another is named; this client shows several servers at once (section 4.9), so clearing on a switch would throw away the other servers' previews and connections. One proven policy instead of a new one; the Go classifier is the specification, and the two implementations share no code, so they share the test corpus |
| D-210 | Content from other sites asks first (UI-21, EXT-1). Each saved server keeps a choice, `auto` or `ask`, unset until the user picks (`SavedServer::external_content`, `external_content` in `profiles.json`; an older file, an unknown value, a value that is not a string or an over-long one reads as unset and never makes the file corrupt); `ProfileStore::set_external_content(key, None)` takes a choice back, but no screen offers that yet (a settings screen, waiting for a mockup; `docs/parity.md`). Items the user lets load one by one are kept per server for the app run only (`owncord_client::Consent`, whose answer the media fetches check as well as the views); that state follows the saved entry's incarnation (`ProfileStore::incarnation`, new each time a server enters the list), so a server forgotten and saved again starts over, and a choice made while a server was not saved moves onto its profile once it is. A concealed item shows only "Load external content from <host>"; its first press on a server with no choice opens the dialog (Cancel focused, Ask each time, Load automatically on this server; Cancel and Escape change nothing), with `ask` it lets just that item load, and with `auto` nothing is concealed. A choice or a single admission redraws every open window. Server-built cards never ask (D-158). A bare `https` link to an image (`is_direct_image_url`, no user information) is such an item whether or not the server built a card for it, as in the current client, and counts toward the five embeds. It loads through the image store as `ImageSource::External(url)`: the same keys (session, source, box), decode limits, memory cache and session end, never the disk cache, but fetch slots of their own (2 per session, 6 in all) apart from the server's (6 and 16), so sites that stall never keep the server's pictures waiting. The fetch goes through `MediaFetch::external`, which the client answers with the broker (D-159) in a partition of the session's own (`session-<id>`), opened when the session enters the registry and ended in the same section that removes it: a fetch that starts after the session ended is refused by the broker, and one already running is dropped by `ImageStore::end_session` (its result is thrown away and nothing is cached). A broker network failure is `Unavailable` (retried after a reconnect, like the server's); a blocked destination, too many redirects, too large or wrong type is `Refused`, retried only by Retry image. The picture has no size up front: it is decoded to fit 420 x 320 (UI-18 single picture) and reserves 320 x 240 until then, so its row changes height once when it arrives | The current client's consent model, for parity; a partition per session rather than per server key keeps a signed-out session's cache and connections from serving the next sign-in; keeping other sites' images off the account's disk cache leaves nothing about what the user viewed from other sites after a restart |
| D-211 | Previews from other sites (UI-20, UI-21): on a server without link cards (`ServerPolicies::link_cards` off), and for a server card that holds only an image, each bare link that is not a direct image becomes `Embed::SitePage` (an `https` page) or `Embed::SiteVideo` (a YouTube link, either scheme); with cards on, a link without a card shows nothing and a server card never asks (D-158). Both count toward the five embeds and show only the D-210 Load button for their link until the server's choice or the run's admitted set lets them. Then a page is fetched once per (session, URL) by `owncord_client::images::SitePreviews` (through `MediaFetch::preview`, the broker's `preview` in the session's partition): one fetch per key, and one preview fetch per session at a time, taken inside the cancellable task before the broker is called, so previews (1) and the image store's slots for other sites (2) stay within the broker's 3 per partition and a page that hangs never queues the session's pictures; the answer kept until the session ends or, past 4096 entries, until it is the least recently drawn settled one (a fetch in flight is never forgotten); a fetch that panics settles as unavailable; an empty answer and a refusal kept too, network failures tried again after a reconnect, a failure tried again once by the card's Retry (`SitePreviews::retry` forgets only that key's failure), the session's entries dropped and its fetches cancelled by the same `Pictures::session_ender` as its images, and a late answer for an ended session thrown away; arrivals bump the picture tick, so rows redraw. A page with no title, description or picture (zero-width characters alone count as blank, `owncord_text::is_blank`) draws nothing (`site_card`) and is not fetched again. A failed preview draws the current client's failed card: the host as the title link, "Preview unavailable", and "Retry preview" only for `Unavailable` (or an expired handle), a refusal being final. While loading, the card shows its host line alone, so the row grows once more when the preview arrives. A picture the site refused or that did not decode is left out of the card; one that did not arrive keeps its box with Retry and loads again after a reconnect. Ended sessions are remembered (the last 64) only so a late redraw starts no fetch. The card picture is `ImageSource::PreviewImage(page URL)`: the image store keys it by the page, and `MediaFetch::preview_image` asks the broker for the page's preview again (a cache hit as a rule) and fetches the handle it returns, so no `ImageHandle` reaches the app or an image key; it is side or wide by the size the page states (unknown: side, decoded to fit a square three times 80 px). A video shows the D-158 card with the still `https://img.youtube.com/vi/{id}/mqdefault.jpg` as an external image and the title the broker reads from `https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={id}&format=json` through the same `preview` call (it already reduces oEmbed JSON to its title), "YouTube Video" until then or without one | The current client's local path (`renderUrlEmbed`, `mediaYouTube.ts`) and its routing of image-only cards; keying the picture by page URL keeps image keys stable for a session, and a handle the broker forgot (4096 per partition) is minted again on the next ask instead of failing for good; no general JSON fetcher is added to the broker. |
| D-212 | Image viewer (UI-22): a click on a picture attachment or on an image link the user let load (D-210) opens `feat-chat`'s `ImageViewer` on the shell's `OverlayHost`, from the main chat, the DM popup and the thread panel alike; link-card pictures and YouTube stills keep their own click (they open the link). The viewer is the window's size over the host's scrim plus `bg_overlay`, one at a time. It steps through the message's pictures, its picture attachments in order then its admitted image links, wrapping round like the current client's gallery; the arrows, the thumbnail strip and "n of m" show only with two or more. Zoom and pan are `owncord-viewmodel::image_view::ZoomPan`, after the current client's `zoomPan.ts`: 100% is the picture fitted to the stage without enlarging, 50% to 1000%, a wheel notch 15% (a touchpad's 40 px count as one notch), +/- and the buttons a factor of 1.3, 0 and Fit back to 100%; zoom keeps the point under the pointer, a drag pans no further than the picture's edges, and a step shows the next picture fitted. It shows the decode the row already holds (the same image-store key, so nothing is fetched again) and asks the store for the same source decoded for the window, the viewport in physical pixels rounded up to 512 per side (at most 16384), so resizing starts a new decode only at those steps; the store's limits, budget and cache apply. When that decode fails or is refused the row's picture stays with "Full-size image unavailable" and Retry image, which forgets only that key's failure; nothing retries it by itself but a reconnect (D-154). Neither decode: "Image unavailable" with Retry image. The top bar holds the author, file name, size and dimensions (the server's, or for an image link the decode's when it is the whole picture), zoom, Fit, Copy, Save, Open original and Close. Copy puts a PNG of the picture on show on the clipboard (`owncord_client::images::encode_png`, off the UI thread); GPUI's Linux clipboards take only text (G-455), so there an image link's Copy copies its link and an attachment has no Copy, as the current client's image menu offers Copy Link only for a public address. Save is the file card's download (D-155, same job, progress and failure); an image from another site has no Save, since the store keeps none of its bytes (D-210) and saving them would need new disk-write code. Open original opens an image link in the browser; an attachment has none, because the server's file route needs the session's token, as the current client also offers it only for a public address. The viewer follows the message's window: the row leaving it (deleted or unloaded) or the session's end (the window resets) closes it, and an edit that drops the picture on show steps to the one now in its place, or the last. Escape, Close or such a close gives the focus back to where it was; a press on a picture keeps the focus where it was (G-456) | The current client's `imageViewer.ts`, `lightboxGallery.ts` and `zoomPan.ts` (gallery order, wrap, zoom limits and steps, open-original rule); one image cache for rows and viewer; no button that does nothing on a platform |
| D-160 | Message actions (lane X): `chat_edit`, `chat_delete` and the reaction frames go out with a request id; `owncord-core::actions::PendingActions` ends each with the broadcast that applies it (`chat_edited`, `chat_deleted`, the viewer's own `reaction_update`), an `error` carrying that id (`Refused`), or `Unconfirmed` after 10 s or when the socket closes (the row then shows whatever the server sends). Edits and deletes wait for the server; a reaction shows at once and is undone if refused, and a reaction already in the asked state is not sent. Pins go over REST (`HistorySource::set_pinned`, `pins`) and apply on success whether or not `chat_pinned` reaches this socket. Which actions a row offers comes from the channel's `can_send`, `can_react`, `can_delete_others`, `can_pin` (`actions::affordances`); an absent verdict hides nothing | The server's only answer to these frames is the broadcast or an error; a reaction is a cheap, frequent toggle the current client also shows at once, while an edit or a delete shown before the server agrees would have to be taken back in view; protocol.md says an absent verdict must not read as `false` |
| D-161 | A `reaction_update` is a change, not a total, so a history page read before it and applied after would miss it, and replaying it onto a page read after would count it twice. Pins and the viewer's own reaction changes are numbered with the edits and replayed onto what a page or revalidation brings (both are idempotent: a pin is a state, the viewer's reaction is matched through `me`); a row that another user reacted to while the read ran is read again (`HistoryQuery::Message`, `before=id+1&limit=1`) until a read completes with no such change, at most 3 reads and 32 rows per window per page. The same read follows a refused or unanswered reaction change, another user's change arriving in the first 5 s of a resume (it may be in a page read during the gap), and a page whose changes no longer all fit in memory; a read started before a resync is read again. A refused change is forgotten (never replayed) and shown undone only when no other change of that emoji is waiting. One broadcast answers only the oldest matching request. Rechecks run 2 at a time with a growing wait on retry; pin calls and pin lists 4 at a time, more are not sent. One pin call per message runs at a time, and its result yields to any pin change of the message seen since it started. A repeated reaction click is judged by the latest change of that emoji still waiting, not by the row (an older echo may have moved it) | Exact totals without a per-user reaction list, which history does not carry; the extra reads only happen when a reaction lands on a row while a page covering it is in flight |
| D-162 | A reply row keeps `ReplyRef { id, snippet }` from `reply_to` and the server's `referenced_message`; core redacts the snippet when the parent's `chat_deleted` arrives (also for a page read before it, through the recent deletes) and shows the parent's new text, cut to 100 characters, when its `chat_edited` arrives, as the current client does. An echo carries only the parent id; the view looks the parent up in the loaded rows. `ReplyTo { id, ping }` rides the outbox entry, so a retry or re-send keeps it | The snippet stays right without a fetch per reply; the outbox already owns every re-send |
| D-163 | Composer autocomplete matching lives in the view model (`autocomplete`) as pure functions over rows it already holds, with the current client's token boundaries and ranking; the Unicode emoji catalog is passed in (`CatalogEmoji`), so the catalog choice is made with the reaction picker | Testable without GPUI; one ranking for the list and the picker |
| D-164 | Threads (lane X) are one whole-value set in core (`owncord-core::threads`, `DeltaKind::ThreadsChanged`) fed by the starter message's `thread` on history pages, `thread_changed`, `thread_create_ok`, `ready.threads` (the follows, authoritative on a full `ready`), `thread_follow_update` and the list route; a starter row carries `thread: Option<ChannelId>` and the view looks the thread up. A deleted id is remembered (256) so a late `thread_changed` does not bring it back. Create, update and follow are answered by their direct `*_ok` with the request id, delete by `thread_deleted`; a create refused with `THREAD_EXISTS` reads the winning thread by id so the caller can open it. A thread's messages are the message window of its id, subscribed through the existing `thread_focus` slot | One source for the chip, the side panel and a future thread list; the server's frames are absolute state, so last write wins is exact REST reads (history pages, the thread list, one thread) note the set's live-change count when they start and do not overwrite a thread a live frame changed since; a starter row a read brings takes its link from the known set (a thread created since links it, a deleted one never comes back). |
| D-165 | The Unicode emoji set comes from the `emojis` crate (D-28) through `owncord-viewmodel::emoji_catalog`: CLDR groups and order, GitHub short names (the CLDR name with underscores where there is none), search words from the CLDR name, and only emoji up to Unicode 15.1. The picker searches with the composer list's ranking (`unicode_rank`). The recent picks (`RecentEmoji`, 20, newest first) are one app-wide entity that lasts for the run and lead the hover bar's quick reactions; keeping them across restarts joins the per-user settings | One maintained catalog for the picker and the `:` list; the 15.1 cut is the current client's and keeps out emoji the system fonts draw as boxes (O-09); the recent list is a convenience, so a run-long list ships the picker now without a new on-disk document |
| D-166 | (The place is changed by D-450: a thread has its own column.) A thread opens as a right-panel cover (`SidePanel::Thread`), like the pins panel: the navigator saves the panel it covers and gives it back on close, closes it with its channel, and publishes the thread as the `thread_focus` slot. The thread panel is a view of its own (`views/thread_panel.rs`) with its own message list and composer; its draft is kept under the thread's id. The starter message and reply count sit above the thread's list, not in the list's start view, which only an empty conversation shows | One right slot keeps the window's layout (D-27) and folds the same way as the pins; a view of its own keeps typing in the thread from redrawing the shell |
| D-167 | Create Thread asks for the name only (31A); the thread gets the server's default idle period (a day). The menu offers it only when `ready.capabilities.threads` is set (core `ServerPolicies::threads`) and core's `affordances` allow it (a user message of a text channel with no thread yet, where the viewer may post). The new thread opens when the thread set has it, since the create's answer can come first | The picked design has no period field, and the default is what most threads use; the capability gate matches the current client, which hides Create Thread on a server without threads |
| D-170 | Message search runs outside the session: `ClientHandle::search(session, SearchRequest)` returns one page (`SearchPage`) or a `SearchFailure` (network, rate limited, bad query, not allowed, other) and sends no deltas. The request goes through the session's `SearchSource` (`RestSearch` over the pinned transport; the fake server's `FakeSearch` in tests). Filters stay text inside `q`, as the server parses them; `owncord_text::search` builds filter tokens and finds the words to highlight (filter tokens dropped, words split as the server splits them, matched letter by letter so offsets stay on the original text). Every page after the first asks newest first with `before`. The view model's `SearchResults` keeps one search: a newer search drops an older reply, hits stay grouped by channel as the current client groups them, a repeated hit is dropped, and a cursor that does not move ends paging. The search is sent 300 ms after the last key, at most every 500 ms, from 2 characters, in the system time zone; a 400 for a request that named a zone is asked once more without it, so a zone the server does not know cannot fail every search | Search results are not shared state and are never live-updated in the current client either; one request and one reply keeps them out of the delta stream and the session queue. The current client's behaviour (`SearchOverlay.ts`, `searchGroups.ts`, `searchHighlight.ts`); the server allows 30 searches a minute |
| D-171 | Jump to a message is a window state, not a view action: core keeps the anchor and reads `messages/around`, so a reconnect, a revalidation and a jump sent with the channel switch all land on the same place, and the view only scrolls when `JumpTarget` arrives. The flash is a viewmodel highlight cleared by a timer in the shell. | One code path for search results, reply quotes, pins and links; the place survives reconnects without view code |
| D-172 | The results panel is shell state, not navigator state: `ServerShell` holds one `SearchPanel` (a `SearchResults`, the scope, the sort, the selected hit) that takes the member list's place while it is open, docked at 1280 px and wider and as an overlay below. `ChatActions::search` returns a GPUI `Task` of the page or the failure, so the app runs the request on tokio with `spawn_tokio` and the shell awaits it on the UI thread and hands the reply to `SearchResults::finish`; a new search drops the task of the one it replaces, and a late reply is refused by its generation as well. `ChatActions::jump_to_message` follows the navigator's channel switch, which D-171 already lands on the same place. Enter in the field opens the selected hit when the field still holds the searched words, otherwise it searches | Search results are not shared state (D-170), so the navigator's `SidePanel` stays a members toggle; returning a task keeps the trait free of channels and callbacks and lets tests script replies and delays; an old request is cancelled instead of left to finish |
| D-180 | The one-time import (11.4) reads the current client's own JSON files in its app data folder (`<data>/com.owncord.client`: `settings.json` key `owncord:profiles`, `certs.json`, `cert_web_pki.json`, `identity_pins.json`) and never writes there. `owncord-client::import` turns them into our types and merges them into the live `ProfileStore`, `PinStore` and `PeerPinStore` (`import` on each): an entry already here always stays, servers go to the end of the list in the old order, and each store writes once through its usual sink. Remembered passwords, Auto connect and the identity key stay behind (keychain only, never read). A part whose own file is unreadable or newer this run is not imported; a part whose old file is unreadable or newer is skipped and named | The app's own changes and the import go through the same locks and writer, so neither overwrites the other; a pin or server the user already confirmed here is the newer decision; passwords and keys never cross between apps (O-03, KEY-3) |
| D-181 | Spellings of one server in the old files (case, a default `:443`, brackets) fold into our key with `owncord_parse::pins`. Certificate pins and renewal records come only from entries stored under their canonical key (`cert_store_key`), the only ones the current client reads; other spellings are leftovers and stay behind. Peer pins of one peer are merged the way the current client reads them (canonical spelling first, then the others sorted by key, `merge_identity_pin_slots`). A renewal record comes along only with its own pin and only when it names that leaf. Fingerprints are lowercased; keys over the pin files' caps are skipped, and a bare IPv6 address is saved bracketed | Import what the current client trusts today and nothing it no longer reads; a key over a cap would make the next load of our own file fail |
| D-182 | The import card (UI-34) opens by itself only on a start with no saved servers, when the current client has servers and the import was never answered. Importing (unless the saved-server file is not saved this run) or Not now records `answered_at` in `<config>/import.json` (`ImportState`, written through the persist writer); a file that does not load counts as answered and is never written. The link under Add Server opens the card again whenever the current client has servers; the offer is about servers, so pins come only with them. Import and the link wait while a sign-in runs, and only an untouched form takes the first imported server. The backend reads the current client's folder off the UI thread and keeps what it read for the Import click; each offered row then shows Imported, Already here (saved before the click) or Not added | Shown once so a server the user removed here does not keep coming back; an unreadable answer file must not nag on every start |
| D-183 | The current client keeps its preferences only in its webview's `localStorage`: a Chromium LevelDB under `<local data>/com.owncord.client/EBWebView/Default/Local Storage/leveldb` (WebView2) and SQLite files (`localstorage/tauri_localhost*.localstorage`, or `storage/**/LocalStorage/localstorage.sqlite3`; WebKitGTK) under WebKitGTK's default `<data>/owncord-client` (Tauri sets a webview folder only on Windows) or `<data>/com.owncord.client`. Only the app's own origin is read (a newer WebKitGTK origin folder only when its `origin` file names `tauri` and `localhost`). `owncord-persist::web_storage` copies each store into a private temporary folder and reads the copy with `rusty-leveldb` and `rusqlite` (bundled SQLite), keeping only `owncord:` keys, capped in count and size; the newest store wins a key. A copy that does not open (a running WebView2 compacted meanwhile) is taken once more, and a reader panic on a damaged table reads as corrupt. Values are clamped like the current client clamps them; Log density has no match and stays behind. `owncord-client::import` maps the values the registry has a key for and sets them through `SettingsStore::set_many`, skipping keys the user already set; a store that does not read is named and the other parts still import | No file of the current client mirrors these preferences, so reading the webview's own store is the only way to bring them over. Maintained readers instead of hand-written LevelDB and SQLite parsing; reading a copy never locks or changes the running client's files. Browser device ids name nothing here, so device choices are not mapped |
| D-184 | Settings > Advanced: the import card's types and drawing live in `owncord_ui::import_card` with handlers passed in, so the sign-in screen and Settings draw one card without a feature importing another. Settings reads the current client's servers each time its window opens and shows the import only while there are any. The sign-in screen is kept while a server is open, so it reads the saved servers again when it comes back. Clear image cache empties the caches of the live sessions through `BlobCache::clear` (they stay open) and deletes the blobs in every account's cache folder; only files with a blob's name go, links are not followed, and a cache that opens meanwhile reads a deleted blob as missing. The videos opened in another app, which lie beside the blobs, go too | One look and one set of texts for the import; a cleared cache must not leave a live index that counts deleted files |
| D-135 | DM message requests live in core (data half; the screens are a later lane). **Wire:** `owncord-proto` gains `DmRequest` (the `dm_request` frame: `id`, `state`, `channel_id`, `sender`, `preview`, `created_at`, `decided_at`), `DmRequestList`/`DmRequestItem` (`GET /api/v1/dm-requests`), `DmRequestState` (`pending`, `accepted`, `ignored`, `deleted`, `blocked`, and `Unknown` for any other text, which is not waiting) and the id type `DmRequestId`; `state` is required (a missing one must never read as pending). **State:** `dm_requests::RequestState` keeps one `RequestRow` per *waiting* request (id, DM channel, sender id, handle and nickname, the held message cut to 200 characters with its time, created time), newest first, as `DeltaKind::DmRequestsChanged { requests }` (the whole list, last write wins, in `DeltaView::dm_requests`; the Direct button's request count is its length, added to the DM unread count as the current client's `directButton.ts` does). Any frame of another state removes the row, so `ignored` is "not in the list", as in the current client's `store.ts`; the sender's avatar URL is dropped on purpose (a stranger's URL, never fetched before an accept). A request's DM is not in `ready.dm_channels` or `GET /dms` until it is accepted, and a request raises no unread count, mention or alert. **Reads:** `DmSource` gains `list_requests` and `decide_request(id, RequestDecision)` (a sibling trait would have meant a new `ConnectParams` field and every struct literal in the repo; the routes are DM routes in api.md); the inbox is read at every `ready` and at every resumed `auth_ok` (the frame is unsequenced and never replayed, a resume has no `ready`), with the history retry delays on the `aux` task. **Race rules (same shape as G-407/G-408/D-193):** each read takes a sequence number and the frame revision when it starts; only the newest read lands (a reconnect's read supersedes an older one answered late), and a request a frame or a decision touched after the read began keeps that word, so the older snapshot neither brings back a request the frame removed nor drops one the frame added; marks the newest read has seen are pruned. **Decisions:** one `SessionCommand::DmRequest { id, decision, reply }` for accept, ignore, delete and block; the 200 removes the request at once (a mark like a frame, so an in-flight read cannot bring it back, and the frame that follows changes nothing); an accept also reads `GET /dms` (merged with the DM close count taken before the call, G-407) and answers the request's DM in the same group of deltas, so it works when no `dm_channel_open` follows; an accept of a request the session no longer holds is answered as gone with no call (only the held row names the DM). A 409 or 404 reads the inbox again instead of guessing and answers `DmError::Stale` (new; "no longer waiting", the UI's own message), other errors map as for DM routes. `Client` exposes `accept_dm_request` (answers the `ChannelId`), `ignore_dm_request`, `delete_dm_request` and `block_dm_request` (the block list is read on demand by `blocked_users`, so a block that failed half way is seen there). The decision routes take no body, so the transport sends `{}`. **Fake server:** `add_dm_request` (frame) and `stage_dm_request` (silent) stand in for the trust rule (the fake has no per-user trust or `allow_member_dms`), the inbox route, the four decisions with the frames the docs promise (`dm_channel_open` then `dm_request` on an accept, `dm_request` with the new state otherwise, 409 for a request not pending, 404 for another user's or an unknown one), `decide_request_elsewhere` and `decide_request_quietly` for another device, `hold_next_request_reads` and `silence_decision_frames` for the races. Left out: a load-failed status for the inbox (a failed read keeps what the frames said and the next connection reads again), the viewmodel entity and the Requests tab, call refusals for a pending request (`CALL_REQUIRES_ACCEPTANCE`, the sender's notice), a rate-limit message of its own | The current client's `message-requests/{api,store,sync,wsHandlers,decisions}.ts` and `directButton.ts` (rules, badge, "a decision's 200 is applied as a frame", "a 409 or 404 refetches"); api.md "Message Requests" and protocol.md `dm_request` (unsequenced, not replayed, the list is the source of truth); the DM pattern of D-130 and D-132 keeps REST out of the reducer and a late answer from undoing a newer frame |
| D-136 | The Requests tab (UI-12) in `feat-chat::views::dm_requests`, a port of the current client's message requests inbox (`Inbox.ts`, `decisions.ts`, `directButton.ts`, `i18n/messageRequests.ts`). **View model:** `DmRequests` (`owncord-viewmodel::requests`) holds each session's waiting `RequestRow`s as core sent them (newest first), fed by `DmRequestsChanged` in the router and cleared at `SessionEnded`; it is an entity of its own, not part of `DirectMessages`, because the DM list wakes the tabs, the popup and the group dialogs and a request is not a DM until it is accepted, so a request arriving must wake none of them. **Screen:** `DirectTab::Requests` is a third tab ("Requests" with an accent count while any wait); the tab lists the intro line of the inbox, then a row per request: an initial for an avatar (never the sender's picture), the name (and `@handle` when a nickname hides it), the time, the held message as plain text (three lines at most, or "This message has no text to preview."), and Accept, Ignore, Delete… and Block…; with none, "No pending message requests.". Delete and Block ask first with the inbox's words (`ConfirmDialog`, Cancel focused); Accept and Ignore go at once. **Direct button:** its one number is the DM mentions plus the waiting requests (the current client's `directButton.ts` adds the requests to the DM count), red while a mention is in it and accent otherwise; plain unread messages stay the dot the button already had, and a number replaces it (the current client counts every unread message in its number; this client's button showed mentions only, UI-12). **API choice:** two methods, not one `decide_request`. `accept_request(session, request, RequestAccepted, cx)` answers `Result<ChannelId, DmError>` and `dismiss_request(session, request, Dismissal, DmDone, cx)` answers `Result<(), DmError>` (`Dismissal`: Ignore, Delete, Block). One method with `Result<Option<ChannelId>, _>` would carry an "is `Some` only for an accept" rule that no type states, and every ignore would take an unused value; as for `create_group_dm` (D-134) the answer of an accept is a channel to show, showing it is the view's decision (is the viewer still on that server, is the window narrow), and a refusal that is only a refusal reuses `DmDone`. **Answers:** `DmError::Stale` shows "{name}'s request was already handled, perhaps on another device. The list was refreshed.", any other refusal "Your choice for {name}'s request didn't go through. Check your connection and try again." (the inbox's two lines), in the row; a refusal frees the row. A yes keeps the row busy until the list drops it (core removes the request in the same group of deltas, D-135). **Races:** (1) each row takes one decision at a time (a busy row ignores every button, so a double click sends one); (2) the accept's answer shows the DM through `DirectDock::show_created`, which checks that the viewer is still on the session that asked (G-414), so a late answer opens nothing on another server; (3) a request that left the list (a frame from another device, a decision elsewhere) takes its row state with it, and an open Delete or Block confirm for it closes (`requests_moved`, run on every list or server change) and the confirm's button re-checks before it sends, so nothing is sent for a request that is gone and a later request with the same id does not come back busy. A press on the confirm does not close the panel (G-560). **Left out:** a toast for a refusal that arrives after the panel was closed (the row simply is not there to show it), the sender's "request pending" notice and call refusals (D-135), roving keyboard navigation of the rows | The design rule for DM screens is "port the current client"; the current client has no Requests tab in a Direct panel (G-562), so the rows, actions, confirms and words of its inbox go into the tab; one entity per kind of data keeps wakes narrow; the request's list is core's truth, so the screen never decides a request left, it only follows | 
| D-190 | Server-wide state outside channels and members lives in `owncord-core::server_state`: the policies (`auth_ok`, `upload_policy`, `game_activity_policy`, `video_bitrate_cap`, `notification_default`, `voice_text_chat`, `server_settings`), the viewer's sidebar pins, the category list and custom emoji and stickers. Each is one whole value and one whole-value delta (`PoliciesChanged`, `SidebarPinsChanged`, `CategoriesChanged`, `EmojiChanged`, `StickersChanged`; last write wins per session). Every `auth_ok` rebuilds the policies from the defaults, so a frame seen before a drop never outlives a reconnect, and the first one always publishes; `server_settings` keys win over the older fields, and a settings value of a shape this build cannot use reads as absent. Pins follow the higher-`rev`-wins rule (an equal `rev` with a different list is taken; `ready` is authoritative). `nsfw_ack` updates the channel row; `channel_update` keeps the viewer's acknowledgement. Their dispatch sits in `session/server_frames.rs` | protocol.md `sidebar_pins_update`, `server_settings` ("a client ignores ... a value it cannot use"), `upload_policy` (only the two lists), `nsfw_ack`; one whole value per kind keeps the merge rule simple and the view free of partial state; a dispatch file of its own keeps parallel lanes out of each other's way in `session.rs` |
| D-191 | Auto-idle is split by layer: `owncord-platform::idle::system_idle` reads the OS idle time (Windows `GetLastInputInfo`; Linux Mutter `IdleMonitor`, then `org.freedesktop.ScreenSaver`, each bounded by 500 ms); `owncord-desktop::AwayWatch` decides away from that poll (every 30 s), keystrokes in our windows and activity the OS cannot see (a sent message), with a ten-minute delay; the app reports the answer to every session on each poll (`ClientHandle::set_away`, idempotent), and the session's `PresenceOut::away` owns the status rule: only an Online the server reported becomes an automatic Idle, only that Idle becomes Online again, a manual pick ends the claim, and a status other than Idle or Online (another device's choice) is never undone (whose status counts: D-265). Another device's manual Idle set while this one is auto-idle reads as ours and becomes Online on return, as in the current client. Before `auth_ok` nothing moves | The current client's `autoIdle.ts` and `src-tauri/src/idle.rs`; the rule in core sees each server's own echo and budget, so several servers and devices stay right without the app tracking statuses; reporting on every poll lets a session that was not ready, or had a full command queue, catch up |
| D-192 | The unread badge is split by layer: `owncord-desktop::badge` holds the label rule (nothing at 0, 1 to 9, then "9+"), draws the Windows overlay and the tray's red dot from pixels, and `TaskbarBadge` sends the count; `owncord-platform::taskbar` draws it (`set_overlay` through `ITaskbarList3` on the window's thread; `LauncherCount`, a Unity `LauncherEntry.Update` signal on one kept session-bus connection that always sends the newest count). The tray's dot and its Ayatana label travel in `TrayState` beside the tooltip, from the same `TrayModel` count. The app pushes the count when it changes, when the main window opens and when it is activated (Windows drops the overlay when the taskbar button is made again) | The current client's `unread_badge.rs`, `unreadBadge.ts` and `text.rs`; one count for the tooltip, the dot and the taskbar keeps them from disagreeing; drawing the images in code needs no image files or decoder; a dock drops a launcher count once its sender leaves the bus, so the connection lives with the app |
| D-193 | Custom emoji and stickers, which `ready` does not carry, are read over REST at each `ready` (`owncord-core::asset_api::AssetSource`: `RestAssets` in production, `NoAssets` over a bare connector, the fake server's lists in tests; `ConnectParams.assets`), both at once on an `aux` task with the history retry delays. `ServerState` counts an epoch per set: every frame and every read started bumps it, and a read lands only if its epoch still holds, so a list read before an `emoji_update` or from an earlier `ready` never undoes newer state. The unread badge adds each signed-in session's open-DM unread messages (`Activity::dm_unread`) to its mentions | The current client's `emoji.store.ts` and `stickers.store.ts` (load at ready, revision guard); every `ready` reads again because a reconnect may have missed a frame; the DM routes' pattern (D-130) keeps REST out of the reducer |
| D-194 | The warm start is split by layer: `owncord-persist::snapshot::SnapshotFile` is the versioned file (`<data>/accounts/<sha256 of the server key>/<userId>/snapshot.json`, owner-only; a corrupt, too large or newer file is renamed to `snapshot.json.set-aside`); `owncord-core::warm::WarmStart` converts it (rows without topic or permissions, at most 2,000 channels, bad rows dropped) and the session shows it as its first delta group, before the first dial; `ready` replaces it by the usual diff, and a counter the server no longer sends is shown as read. The session hands a fresh `WarmStart` to its `WarmSink` only after a `ready`, at most every 30 s and only when it changed, and once more when it ends (up to 1 s). A failed write is tried again at the next tick. `owncord-client::WarmFile` writes on the blocking pool, a later save winning over an older one still waiting; `WarmFiles` (one per sign-in flow) gives every sign-in of an account the same open file, so a sign-in reads after the last session's save. Sign-out and forget close it before the account folders go, forget also for a sign-in still starting, so a late save cannot bring the file back; sign-in opens the last channel only while the tree it shows still holds it. It is read at sign-in (after the REST login), so the channels, counters and last channel show while the socket connects; the startup phase 1 skeleton before sign-in waits for a sign-in from the saved token | Each layer stays in its lane (persist knows no rows, core no files); a session that never connected keeps the older snapshot instead of an empty one; the close gate is the one ordering that sign-out must win; the per-account folder is what KEY-6 already wipes |
| D-250 | The voice engine decides who speaks (`engine/speakers.rs`): the media server's detection with a 200 ms hold, replaced for a member by its own `voice_speaking` report for 3 s, dark while muted; the whole lit set, this user included, goes out as `VoiceOutputKind::Speaking` when it changes. `OutboundSignal::Speak` carries `Option<bool>`, so a gate that stops deciding says so (closes G-219). Core and the orchestrator drop a `voice_speaking` they have no room for instead of parking it or asking for a resync | The current client's rules (`roomSpeakers.ts`), written here because they join two sources no library knows about; one set in the engine means the client, the tree and the panel show the same rings; a ring is repeated every second while lit, so a lost one heals itself |
| D-251 | Call statistics are read from the room every 2 s: round trip (`None` until measured), audio loss over at least 200 packets, the audio bitrate sent. The video field left the API until video exists | The current client's `connectionStats.ts`; counting loss over too few packets reads one lost packet in a silent call as a bad line |
| D-252 | Per-person call volumes are saved per server on this device in `<config>/peer_volumes.json` (at most 1,024 a server, least recently set evicted), handed to the engine in one `SetPeerVolumes` behind each `Connect`; the mixer keeps a volume for someone with no track without a command. The file is written through the same debounced saver as the settings | The current client keeps `userVolume_<id>:<host>` in local storage, per device; one directive keeps a call's controls far below the engine's queue whatever is saved; a slider drag writes once |
| D-253 | One-time voice messages (refused join, ended or moved call, device trouble) are `VoiceNotice` values on a bounded queue taken by the app, apart from `CallStatus`. `VoiceError::Device` became `VoiceOutputKind::Device(DeviceReport)` (kind and `Working`, `Switched`, `Missing` or `Failed`) and `VoiceError::Microphone` | A status holds only the newest value, so an event kept there is lost or shown twice; the UI needs to know which device and what happened to say something useful |
| D-254 | Switching voice channels keeps the held call until the server grants the new one, and a join has 15 s to be answered; channel passwords go with the join (`join_voice_with_password`). Replaces the rule that a join first left the held call | The server checks password, rights and room before it touches the old call and leaves that one itself (the current client's `joinClick.ts`, `joinRequest.ts`); a refused click must not cost the user the call they are in |
| D-255 | A held call the server dropped while the socket was away is joined again once after 1 s, without `user_initiated`, unless a `voice_state` in that second shows the account in a call on another device. Replaces "a `ready` roster without the user ends the call" | The current client's behaviour; the server keeps a call 15 s, and a longer drop is still not the user leaving. A kick shows as a refused join or a `voice_disconnected`, so nobody stays in against a moderator; the second lets the state replayed after a resume arrive before the join, which would move the call |
| D-256 | The engine joins a lost room again after 3 s, four times 6 s, then every 15 s, until 5 min after the loss, whatever reason the media server gave; a room the SDK does not restore in 10 s counts as lost; a first join keeps its four tries. The access token is refreshed every 4 min (`voice_token_refresh`), soon after a resumed socket, and again after 61 s without an answer | The current client's `livekitReconnect.ts`, `roomEventHandlers.ts` and `voiceTokenManager.ts`: long enough for a restart of the media server, bounded so the others do not see an absent user for longer; a token lives five minutes and the server takes one refresh a minute |
| D-257 | The room receives only microphones (automatic subscribing off, each one asked for when it is published encrypted) and sends its own with the server's `voice_config` bitrate. The media server's permission decides whether a microphone is published: taking it away ends the publication here too, giving it back publishes a new one, and `VoiceOutputKind::ListenOnly` tells the client. After a full reconnect frames wait until the republished track is known to be encrypted with the call's send slot, and one that is missing is published anew. The engine announces `vp8` and `h264` | Nothing is downloaded that is not played; the SDK does not report a track the server withdrew (G-611); a codec left out of the announce lowers everyone else's video; the key-holder change in D-55 follows the current client (`e2eeAnnounce.ts`) |
| D-270 | The viewer's own typing: a composer calls `ChatActions::typing` on each change of its text that the view did not make itself (`views/own_typing.rs` compares with the last text it put there, so a draft that comes back, a send or an emptied box says nothing), and core sends `typing_start` at most once per 3.2 s and channel (`TypingOut`), only on a live connection and never where the channel's `can_send` is false. Nothing is queued: what was typed offline is not sent after a reconnect | The server drops a second frame within 3 s without an answer, so spacing in core (a little more than 3 s, for uneven delay) saves the frames for every composer at once; a late typing line would be wrong |

### 15.2 Maintainer decisions (2026-12-16)

Each was put to the maintainer with the trade-off shown; the recommendation
was chosen in every case and is now binding.

| ID | Question | Decision | Trade-off accepted |
| --- | --- | --- | --- |
| O-02 | Several servers live at once, and is B3 a gate? | Several live sessions, one `ServerSession` per profile, on condition that B3 holds; B3 is the gate for it (revised 2026-12-22; until then one live session and B3 non-gating) | Memory and test cost for unread marks and notices from every server |
| O-03 | Coexistence and migration with the current client | Side by side; one-time import of profiles, pins, settings; new voice identity key | Peers see "new key" once vs copying a private key between apps |
| O-04 | Installer and updater tooling | cargo-packager plus own updater; revisit Velopack if update size hurts | Known trust model vs delta updates |
| O-05 | Inline video attachment playback | Poster plus "open externally" until phase 4, then OS decoders behind one player interface | Smaller scope now vs parity gap until phase 4 |
| O-06 | YouTube embeds | Thumbnail card that opens the browser (revised 2026-12-23: on Windows the video plays in its message, D-455) | No web view vs no in-app playback |
| O-07 | Spell check in the composer | After parity, not a release blocker | Earlier release vs parity gap |
| O-08 | Local message cache: keep SQLite and cached message bodies in v1, or cut them? | Cut for v1 (no SQLite, no cached bodies): structure-only snapshot (channel tree, read state, last navigation) in one versioned file; outbox and drafts in a small sealed file; SQLite returns when local search or an offline cache is scoped | Less code, no C dependency, no keychain read on the start path, no stale-content risk vs no cached messages at start |
| O-09 | Colour emoji | System fonts if the spike shows correct rendering on both OS; otherwise a bundled set after a licence check | Smaller binary vs consistent look |
| O-10 | Upstream OwnCord changes | Yes, incrementally: payload shapes in `schema.json` for both clients; shared policies into `owncord-parse` | Server-repo work vs hand-transcribed shapes that can drift |
| O-11 | Windows code signing | Apply to a free open-source signing service now; unsigned only until approval | Publisher shown as the service vs cost of a certificate |
| O-12 | Update source and default | GitHub Releases directly, background checks on by default with a first-run disclosure and a setting; server relay optional later | Timely updates vs a default contact with a third party |
| O-13 | Linux `.deb` updates | Signed apt repository before the first stable release | Native apt flow vs a privileged helper |
| O-14 | Trim CI and review load during the spike? | Apply only until the go/stop decision: defer mutation testing, duplication and coverage ratchets, iai-callgrind, golden screenshots, the reproducibility gate, MSRV and the weekly drift job; three reviewer roles (security, concurrency/protocol, voice); restore everything at phase 2 entry. Answered by D-461: fuzzing is back, the rest waits for the first release | Faster go/stop with fewer gates vs the full quality process from day one |

### 15.3 Pending technical evidence

Link probe (D-05; `ring` and duplicate HTTP stacks from livekit-net), IME
probe, E2EE interop probe, Windows camera library (D-15), tray and
global-hotkey message delivery under GPUI's Windows loop (D-19), whether
`livekit` can run with `default-features = false` once the transport hook is
registered.

---

## 16. Gotchas policy

`docs/gotchas.md` and, since 2026-12-22, one file per entry in `docs/gotchas/`
record every problem met during the work so nobody solves it twice. A new entry
is `docs/gotchas/G-NNN.md` with a `#` title. Format per entry:

```
### G-NNN Short title
- Symptom: what you see (error text, behaviour).
- Cause: why it happens.
- Fix: what to do (or the workaround and its exit condition).
- Date: YYYY-MM-DD (found); Status: open | workaround | resolved (date).
- Refs: crate versions, files, links.
```

Add an entry when: a build, link, toolchain or CI problem took more than a few
minutes; a library or the protocol behaved differently from its docs or our
assumption; an upstream bug needed a workaround or pin; a platform difference
mattered; a test was flaky for a reason worth knowing. Entries describe library,
protocol and platform behaviour in neutral language. A requirement that this
repository's own code does not yet meet is written as a requirement (section 7),
not as a gotcha; its gotcha, if any, lands in the PR that meets it. A PR that
hits a problem adds the entry in the same PR; reviewers check it. Entries are
never deleted once published.

---

## 17. Reuse map

Rust modules of the current client (`Client/src-tauri/src/` in OwnCord) and
where they go. Copied files keep their licence header and name the source path
at the top. Command-layer glue is not copied.

| Source module(s) | Target | Notes |
| --- | --- | --- |
| `crates/owncord-parse` | git dependency | Used as is |
| `tofu.rs` (verifier logic) | `owncord-transport::tls` | Adapted to `PendingCert` and the writer sink |
| `credentials.rs`, `credentials/`, `secret_store.rs`, `secret_store/` | `owncord-platform::keychain` (store calls) + `owncord-client::credentials` (logic) | New service name and account scheme |
| `dpapi.rs`, `fallback_crypto.rs` | `owncord-client::sealed_secrets` | Opt-in fallback (KEY-4, D-486) |
| `json_store.rs` | replaced by `owncord-persist` | `tempfile`-based |
| `external_content.rs`, `external_content/` | `owncord-transport::broker` (fetching) + `owncord-desktop` (policy) | SSRF rules unchanged |
| `external_open.rs` | `owncord-platform::open` + `owncord-desktop::open_policy` | |
| `file_transfer.rs`, `files.rs` | `owncord-transport::files` + `owncord-text` (name sanitising) | |
| `game_activity.rs`, `game_activity/` | `owncord-desktop::game_activity` (rules) + `owncord-platform::process` (enumeration) | About 5k lines, mostly safe logic |
| `media_activity.rs`, `media_activity/`, `windows_media.rs`, `linux_media.rs` | `owncord-desktop::media_activity` + `owncord-platform::media_session` | SMTC / MPRIS adapters in platform |
| `ptt.rs`, `shortcuts.rs`, `mouse_buttons.rs`, `portal_shortcuts.rs`, `portal_shortcuts/` | `owncord-desktop::ptt` (state machine) + `owncord-platform::input` (backends) | |
| `idle.rs`, `idle_wayland.rs` | `owncord-platform::idle` | |
| `notification_bus.rs`, `message_notification.rs` | `owncord-desktop::notify` (text, escaping) | Delivery through GPUI's notification API; keep only what GPUI lacks |
| `unread_badge.rs` | `owncord-desktop::badge` + `owncord-platform::taskbar` | |
| `tray.rs` | `owncord-desktop::tray_model` + `owncord-platform::tray` | `tray-icon` with `ksni` |
| `autostart_entry.rs` | `owncord-desktop::autostart` + `owncord-platform::autostart` | New app id |
| `window_prefs.rs`, `window_activation.rs` | `owncord-desktop::window_prefs` + `owncord-app` | |
| `crash_log.rs`, `crash_line.rs`, `exception_log.rs`, `exit_info.rs`, `stderr_capture.rs`, `system_crash_report.rs` | `owncord-platform::crash` + `owncord-desktop::crash_format` | Webview failure watching not needed |
| `launch_env.rs`, `portal_app_id.rs`, `realtime_limits.rs` | `owncord-platform` | |
| `text.rs`, `region.rs` | `owncord-ui::i18n`, `owncord-platform::region` | |
| `update_commands.rs`, `update_commands/`, `deb_install.rs` | `owncord-client::updater` (logic) + `owncord-platform::install` (handoff) | Android parts excluded |
| `native_voice/` (session, keys, capture, playout, volume, hotplug, stats, mic_test, app_sound, codecs, camera, camera_preview, screen, share_audio, music, stream_format) | `owncord-voice` | The loopback video transport (`video.rs`) is replaced by the mailbox path |
| `windows_app_audio/` | `owncord-voice::app_audio` (Windows) | |
| `popout.rs` | `owncord-app` (GPUI windows) | |
| `ws_proxy.rs`, `http_proxy.rs`, `livekit_proxy.rs`, `proxy_common.rs`, `loopback_no_proxy.rs`, `http_pool.rs` | not needed | Pinned TLS is applied directly; LiveKit uses the transport hook |
| `gpu_adapter.rs` | `owncord-voice` (video), setting in Settings > Voice & video | The choice of graphics card for video on Windows stays (maintainer, 2026-12-22); built with the camera and screen share of phase 3, which also finds out how the engine picks its card |
| `linux_pinch.rs`, `linux_spellcheck.rs`, `windows_share_bar.rs`, `exit_watch/` webview parts | not needed | Webview-specific |
| `sync.rs` | `owncord-desktop::sync` (or each crate's own copy) | The single poison-tolerant lock helper, kept with its lint |
| `diagnostics.rs` (panic part) | `owncord-app` panic hook | Webview parts not needed |
| `commands.rs`, `active_session.rs`, `config_gates.rs`, `constants.rs`, `lib.rs`, `main.rs`, `native_voice/page_gone.rs` | not copied | Command-layer, webview and bundle glue; the rules they enforce are restated in sections 3 and 7 |
| `android_*`, `call_service.rs`, `mobile_audio.rs`, `idle_android.rs`, `push.rs`, `metered_network.rs`, `share_in.rs` | excluded | Android-only |

---

## 18. Developer setup

- **Toolchain:** `rustup` reads `rust-toolchain.toml`. Windows: MSVC build tools
  and the Windows SDK (`fxc.exe` for GPUI shaders); enable long paths. Linux:
  the GPUI packages (xkbcommon, wayland, vulkan loader, xcb, fontconfig,
  freetype, dbus, glib) and `libsecret`/a running Secret Service for keychain
  tests.
- **Voice builds:** `scripts/webrtc-toolchain.sh` fetches the pinned prebuilt
  libwebrtc, verifying its SHA-256, installs clang 21 on Linux, and prints the
  environment (`LK_CUSTOM_WEBRTC`, compiler variables); Windows uses the
  `+crt-static` rustflags in `.cargo/config.toml`. Only `owncord-voice` and
  `owncord-app` need it.
- **Local server:** `scripts/realserver.sh build` builds the OwnCord server at
  the pinned commit and `scripts/realserver.sh test` runs the scenarios against
  it, one fresh server and LiveKit per test (D-32).
- **Checks:** `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo nextest run --workspace`,
  `cargo test --workspace --doc` and `cargo xtask all`.
- **Logs:** `OWNCORD_LOG=debug` raises our targets; LiveKit and libwebrtc stay
  capped at `warn` unless `OWNCORD_LOG_MEDIA=1` is also set on a development
  build.
