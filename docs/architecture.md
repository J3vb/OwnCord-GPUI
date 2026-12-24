# OwnCord native desktop client: architecture

Status: baseline revised 2026-12-16 after the architecture and concurrency
reviews; the full build is under way. Changes go through a PR that edits this
file and adds a decision in `docs/decisions/`.

This client is written in Rust with GPUI for Windows and Linux. It is being
built to become the OwnCord desktop client, with the same features as the
current desktop client except the items listed as non-goals. Nearly all of them
are built; `docs/parity.md` says what is missing. The plan of the spike that
came before is in `docs/history/spike-plan.md`.

This document is self-contained: requirement IDs (`TLS-1`, `KEY-5`, ...) are
defined in section 7, budget IDs (`B1`..`B13`) in section 1. Two companions are
kept current: `docs/parity.md` (every feature of the current desktop client and
its status here) and the gotchas (every problem hit, section 16). The wire
protocol reference is OwnCord's `docs/protocol.md` and `docs/api.md` at the
pinned commit (section 5).

---

## 1. Goals, non-goals, quality bar

### Goals

1. Full feature parity with the current OwnCord desktop client, on Windows
   10/11 (x64, and ARM64 since the first release, D-364) and Linux x64 (Wayland
   and X11); Linux on ARM later.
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
   a decision records why.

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

- Zero known defects at merge; no new hidden debt. Every `#[expect]` gives its
  reason, and no test is ignored (D-555).
- No panics in production code paths (`unwrap_used`, `expect_used`, `panic`,
  `todo`, `unimplemented`, `dbg_macro` denied); parsers also deny
  `indexing_slicing` and `arithmetic_side_effects`.
- `unsafe_code = "forbid"` everywhere except `owncord-platform` (section 2).
- Budgets (gating on mid-tier reference hardware: 4C/8T laptop, 16 GB,
  integrated GPU, 1080p 60 Hz). The table below holds them; changing a number
  is a reviewed PR with before and after data.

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

CI runners render with software Vulkan, so CI gates what hardly moves there,
with ceilings close to today's numbers in `budgets.json` (D-552): B5 on a PR
that changes the app or a crate (D-460), B1, B1c, B2, B3 and B7 at night, B12 and the
installers with the packages. The other numbers are measured on release builds
(`docs/measurements.md`) and on reference machines.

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
it receives typed, validated, bounded values.

### 2.2 Repository layout

```
Cargo.toml                 workspace, [workspace.dependencies]
rust-toolchain.toml        pinned toolchain (the app's toolchain)
deny.toml  clippy.toml  .config/nextest.toml  .cargo/  .github/
budgets.json               sizes, times and memory that CI holds us to (D-552)
rules/  sgconfig.yml       rules for our own code, for ast-grep
crates/                    no crate here depends on GPUI
  owncord-proto/           L0  wire types: generated constants + payload shapes + fixtures
  owncord-text/            L0  message markup parser -> RichText AST, link and unicode policy
  owncord-crypto/          L0  voice E2EE primitives, identity pins, safety numbers, sealing
  owncord-voice-api/       L1  VoiceEngine trait, VoiceDirective/VoiceInbound/VoiceOutput, VoiceOwner
  owncord-transport/       L1  the only crate that opens network connections
  owncord-persist/         L1  atomic files, versioned documents, paths
  owncord-platform/        L1  thin OS adapters: the only crate with unsafe and OS API crates
  owncord-desktop/         L2  safe logic over platform adapters (notifications, tray, games, idle, ...)
  owncord-core/            L2  session engine, REST API, domain state, outbox, subscriptions
  owncord-voice/           L2  implements VoiceEngine: LiveKit room, audio, video mailbox, E2EE
  owncord-client/          L3  facade: server sessions, settings store, voice orchestration, images
  owncord-testserver/      dev: scripted fake server
  owncord-realserver-tests/ dev: scenarios against the real server at the pinned commit
  owncord-bench/           dev: the message mix and the memory and tick counters of measurements
app/                       GPUI and gpui-kit live only here
  owncord-bridge/          L4  tokio runtime global, spawn bridge, event pump
  owncord-viewmodel/       L4  GPUI entities per domain, fed by deltas; Navigator/VisiblePanes
  owncord-ui/              L4  gpui-kit facade, theme, UI text, shared components
  owncord-services/        L4  what every feature shares and that fetches or saves (D-449)
  features/feat-*/         L5  one crate per feature area, owns its screens
  owncord-app/             L6  binary: shell, composition, OS integration, real voice engine
xtask/                     repo checks
fuzz/                      cargo-fuzz targets (own lockfile; markup's are in crates/owncord-text/fuzz)
tests/interop/             dev: voice interop test (real client stack + synthetic audio device vs the current web client)
patches/                   patched third-party crates, only when unavoidable (section 9.8)
packaging/                 installers, packages, release and licence notices
probes/                    standalone probe programs, not part of the workspace
scripts/                   protocol update, toolchain, real server, measurements
docs/                      this file and the records; docs/README.md is the index
```

Feature crates: `feat-connect` (sign-in, servers, certificate prompts),
`feat-chat` (channel tree, messages, composer, and the DMs, threads, members,
search and viewer screens), `feat-voice-ui` (the call surface and its video),
`feat-settings`, `feat-profiles` (the profile card, the note on it and the
menu of a person), `feat-forums` (forum channels) and `feat-moderation` (the
Moderation Center, reports, appeals, bans, purge, warnings and the join alarm).
A new area gets its own crate when it grows too large for one of these.

How the code inside a crate is laid out. New code follows this; older files
move there step by step.

1. A production file has at most 500 lines, not counting the test module at its
   bottom. A test file has at most 1,500. A function has at most 100 lines, 20
   branches and 4 levels of nesting. A folder holds at most 20 `.rs` files side
   by side.
2. The folder names the subject and the file names the part. No folder or file
   is named after a technique such as views, parts, rows, helpers or utils.
3. A subject has the same name in every layer.
4. A module with files of its own is `foo.rs` beside `foo/`, not `foo/mod.rs`
   (`tests/common/mod.rs` is the exception). `lib.rs` is an index: docs, `mod`,
   `pub use` and the one entry function.
5. Shared UI has one place. A control any app could have belongs to
   `owncord-ui`'s kit. A part that knows OwnCord and that two features draw
   belongs to `owncord-ui`'s shared components. A part one feature uses stays in
   that feature, and moves up in the pull request that brings the second user.
6. Features never name each other. What two of them need is in
   `owncord-services` or `owncord-ui`.
7. There is one way to reach the server for each kind of call. A call that reads
   or changes what the session holds goes from the view through the feature's
   trait to `ClientHandle` and the session. A plain call (D-445) goes from a
   dialog through the client's `Arc<dyn XApi>`. Bytes go through a desk in
   `owncord-services`.
8. A feature reaches the app through one trait, `XActions`, in `src/actions.rs`
   (a folder `src/actions/` when it is cut by subject). Key actions and
   `bind_keys` are in `src/key_bindings.rs`. An answer is a
   `Task<Result<T, E>>`: no callbacks, and no default method that does nothing.
9. A feature has one entry: `register(..)` when it owns a route, `init(..)` when
   the app places what it returns.
10. A global has one owner: a private newtype in the file of its type, read with
    `X::get(cx) -> Option<..>` and set once at the start.
11. Tests are grouped by subject, in `tests/<subject>.rs` or
    `tests/<program>/<subject>.rs`. Helpers are written once in
    `tests/common/mod.rs`, and fakes once behind a `test-support` feature.

### 2.3 Crate responsibilities

What a crate owns and what it never does is written at the top of its
`src/lib.rs`. It is not repeated here. A feature crate never depends on another
feature crate or on `gpui-kit`, and reaches the `crates/` only through what
`owncord-client` re-exports.

### 2.4 Dependency rules (CI-enforced)

The allowed direct dependencies are data in `xtask/layers.toml`, with the
reasons as comments: which workspace crate may depend on which, and which
third-party crates only some crates may name (network crates only
`owncord-transport`, LiveKit only `owncord-voice`, `gpui-kit` only
`owncord-ui`, OS APIs only `owncord-platform`). An edge between workspace
crates that the file does not list is refused. App crates use only the types
and `ClientHandle` that `owncord-client` re-exports; review checks this.

Only `owncord-app` depends on `owncord-voice`, so libwebrtc is linked into the
app binary, the voice crate's own tests and the interop test program
(`owncord-interop-tests`, a dev crate under `tests/interop`, D-58), and nowhere
else. Every client, view model, UI and feature test uses `FakeVoiceEngine`.

`cargo xtask all` runs the repo checks (`xtask/src/main.rs` names them).
Besides those below, `check-clippy-config` holds `app/clippy.toml` a superset of
the root `clippy.toml`, and `check-patches` checks the patched crates.

Enforcement:

1. `cargo xtask check-deps` reads `cargo metadata`, takes the direct
   dependencies of each workspace member and fails on any edge that
   `xtask/layers.toml` does not allow. It also fails unless `cargo tree -i gpui` resolves exactly one
   version, equal to the version `gpui-kit` pins.
2. Ways out to the network (TLS-1): `layers.toml` gives the HTTP, WebSocket and
   TLS crates to `owncord-transport` alone, and `clippy.toml` bans opening a
   socket or joining a voice room elsewhere.
3. `cargo xtask check-unsafe`: `unsafe` only in `owncord-platform`, which uses
   `#![deny(unsafe_op_in_unsafe_fn)]`, clippy `undocumented_unsafe_blocks` and
   `multiple_unsafe_ops_per_block`, and a `// SAFETY:` comment per block. All
   other crates inherit `unsafe_code = "forbid"`.
4. `deny.toml` lists the banned crates and features, each with the reason:
   other TLS stacks, GTK, wildcard versions, unknown registries and git sources.
5. `clippy.toml` lists the banned methods, each with the reason: queues without
   a bound, blocking on a future, decoding a picture without limits; and in
   `app/clippy.toml` the file system. Exceptions use
   `#[expect(..., reason = "...")]`.
6. `cargo xtask check-limits`: the length of files and functions, and how
   branched a function may be. Older code over a limit is on a list that only
   shrinks (D-550).
7. `rules/checks`, run by `scripts/check-rules.sh`: which crate may use which
   part of the client, where a secret comes out of its wrapper, how an HTTP
   client is built, who may use the web view (D-456), no address given to
   `img()` (IMG-7), no text on screen outside the text table (D-552), no method
   that ignores which server it is asked for (D-558).
8. `cargo xtask check-manifests`: exact pins, test features only in
   `[dev-dependencies]`, and lists that have to say the same in two files.
9. `cargo xtask check-docs`: an id, a link and a path that a document or a
    comment cites exist, an entry file has its form (section 16), and comments
    name no work package, lane or phase (D-554).
10. `cargo xtask check-unused`: no `pub` item or UI text that nothing uses
    (D-556).

---

## 3. Runtime and threading model

### 3.1 Threads

| Thread(s) | Runs | Rules |
| --- | --- | --- |
| GPUI main thread (foreground executor) | Input, layout, paint, entity updates, `cx.spawn` tasks | Never blocks; no `block_on`, no file or DNS I/O, no wire parsing, no markup parsing. |
| GPUI background executor | Small CPU jobs started from the UI (local fuzzy search) | `Send` futures only; never tokio I/O |
| tokio multi-thread runtime, `worker_threads = min(4, cores)`, `max_blocking_threads = 32`, named `oc-rt-*` | Network tasks, sessions, reducers, REST, image fetch, voice signalling and E2EE | Never touches a GPUI type |
| tokio blocking pool | file writer, keychain calls (with timeouts), image decode (semaphore: one per core, at most 4; 2 when the count is unknown) | Each use has a concurrency cap and a timeout |
| Video thread (one per process, `oc-video`) | I420 scale and convert for path B (section 9.6) | Never shares a lock with the UI |
| libwebrtc threads | Media encode/decode, network | Owned by the SDK |
| Audio callbacks (cpal) | Capture and playout | No locks shared with UI, no allocation, wait-free SPSC rings (`rtrb`), fixed-size buffers |

### 3.2 The bridge (`owncord-bridge`)

GPUI executors are not tokio; a tokio-reactor future polled on a GPUI executor
panics or never wakes (`docs/gotchas/`). The bridge is ours (no published
crate supports gpui 0.3) and is small and heavily tested.

- `Tokio::init(cx, slot)`: stores the `RuntimeSlot` in a GPUI `Global`. The
  runtime is built in `main` before GPUI starts.
  `Tokio::for_tests(cx)` (feature `test-support`) puts the test's own executor
  in its place.
- `spawn_tokio(cx, fut) -> gpui::Task<Result<T, Cancelled>>`: spawns on tokio,
  awaits the `JoinHandle` on the GPUI background executor, aborts the tokio
  task when the GPUI `Task` is dropped.
- `ask(cx, lost, call) -> gpui::Task<Result<T, E>>`: `spawn_tokio` for a call
  that answers with a `Result`; `lost` is the answer when none came because
  the runtime ended.
- `run(cx, work) -> gpui::Task<()>`: the same for work without an answer.
- `follow(rx, cx, each) -> gpui::Task<()>`: calls `each` on the foreground with
  the newest value after every change of a `watch` channel.
  `owncord_services::follow_settings` does it for a group of the settings and
  starts with the values now.
- `EventPump`: one per client. The tokio side writes into a coalescing
  `DeltaAccumulator` (section 4.4) and sets a wake flag; the foreground loop
  awaits the wake, swaps the accumulator out in O(1), applies it to entities
  and notifies only changed entities. The reducer never waits on the UI: the
  accumulator never blocks a producer. Per-turn work is capped (2 ms or 2,000
  deltas) and is split **only at source-event boundaries**, so a `ready` diff
  is never half-applied. Bursty sources are rate-floored to one apply per 8 ms.
- Pictures do not go through the bridge: each `VideoView` of
  `owncord-voice-api` holds the newest one until it is drawn (section 9.6).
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
| Core -> voice orchestration (`VoiceInbound`) and voice -> core (`VoiceOutput` frames) | bounded 256 each, ordered, lossless | On full: roster changes are rebuilt from a roster snapshot (`VoiceInboundEvent::Resync`); signals a roster cannot carry (token, ready, resumed, moved, disconnected, join failed) wait in order for room (up to 16); past that they are dropped and the resync says so (`lost`), and the orchestrator ends a held call the roster no longer lists (9.2) and gives up an outstanding join with `voice_leave`; never dropped silently |
| Audio capture -> encoder, decode -> playout | SPSC ring, <= 200 ms | Drop oldest back to prime |
| Video decode -> UI | one-slot mailbox per track subscription | Overwrite |
| Image fetch/decode | work queue 256 with cancellation by visibility epoch | Drop lowest priority |
| Logs | `tracing-appender` non-blocking, lossy | Drop with counter |

### 3.4 Cancellation and ownership

- Every long-lived task is owned: by a `JoinSet` inside the struct that
  started it, or by a GPUI `Task` stored in the entity that started it.
  Dropping the owner cancels the task. No detached `tokio::spawn` (review rule).
- Identities, from widest to narrowest:
  - `SessionId`: one per sign-in to a (server, account), a process-wide
    generation counter. Every `Delta`, request result and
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
- A local echo is keyed by `MessageKey::Local(ClientMessageId)` until
  reconciled.
- Repeating strings (user names, role names, emoji names) are interned as
  `Arc<str>`.
- The reducer computes only **server-truth** derived data: effective
  permissions per channel, member sort order, unread and mention counters.
- **Presentation** data (day dividers in the local timezone, author grouping,
  density-dependent layout, block-list filtering) is computed per window in
  `owncord-viewmodel` and invalidated by the relevant settings, timezone
  changes and block-list changes. Never in `render`.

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
- The kinds are `DeltaKind` in `crates/owncord-core/src/delta.rs`, where each
  variant says what it carries. A message delta names its window.
  `MessagesPrepended` holds older history, oldest first, and only rows new to
  the window. `MessagesUnloaded` is for rows that left the window without being
  deleted. Member profile and presence are separate rows (`MemberRow`,
  `PresenceRow`), so a status flip never touches the profile; an unknown status
  text reads as offline.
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
models several visible conversations. `Navigator`
(`app/owncord-viewmodel/src/navigator.rs`) holds them: the main pane's `Route`
(`Connect`, `Server { session }` or `Channel { session, channel }`) and, as
fields beside it, what stands around it: the member list, the thread beside the
chat (D-450), the pop-out of pins or threads, the DM tabs of each session, the
open DM popup and the Direct popup.

`Navigator` is the single writer. From it the view-model layer publishes
`VisiblePanes` (defined in `crates/owncord-core/src/session/subscriptions.rs`: the
session, the channels and popups on screen, the window's focus and which panes
are scrolled to the bottom) to the client over a `watch`. Core derives from
`VisiblePanes`, and nothing else does:

- exactly one `channel_focus` (main channel, `read: false`) per change;
- the `thread_focus` slot;
- explicit `mark_read` for each visible pane the user is actually reading
  (window focused, scrolled to the bottom); reading short of the end comes as
  its own `Seen` command (D-274);
- notification suppression for visible panes while the window is focused.

The view models are GPUI entities, one per domain slice. `ViewModels` in
`app/owncord-viewmodel/src/models.rs` lists them; `models/apply.rs` routes each
delta group to the ones it changes, which alone notify.

Chatty signals live in their own small entities. Where one also holds quiet
state, the sidebar, the member list and the messages follow a `Revision` of
that state and not the entity: `ViewModels::audiences` says for each entity
what each of the three follows (D-565).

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

- A profile is a `SavedServer` (`crates/owncord-client/src/profiles.rs`),
  stored as a `ProfileEntry`.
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
| Bits of a role's permissions | OwnCord `Server/permissions/permissions.go` | `crates/owncord-proto/schema/permissions.json`, read from it by `scripts/update-protocol.sh`; `owncord_proto::permissions` |
| Wire transcripts | OwnCord `protocol/fixtures/epoch-<N>/`, `link-url-normalisation.json` | `crates/owncord-proto/fixtures/` (copied, never edited) |
| Payload shapes and behaviour | OwnCord `docs/protocol.md`, `docs/api.md` | `owncord-proto/src/payloads/*.rs`, hand-written per domain, each struct citing its doc section |
| Shared pure parsers (pins, proxy host, voice URL, notify escaping) | OwnCord `Client/src-tauri/crates/owncord-parse` | git dependency |

One commit pins all of them: `crates/owncord-proto/schema/OWNCORD_COMMIT`; the
`owncord-parse` `rev` must equal it (`scripts/update-protocol.sh` writes
both). At that commit the schema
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
- `scripts/update-protocol.sh --check` (PR gate, "Quick checks"): re-fetches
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

- WS `error` frames carry `code` (`WsErrorCode`, generated) and the request
  `id`; the request's caller receives a typed error. REST errors carry `error`
  (`RestErrorCode`, generated).
- `owncord_ui::errors::refusal` picks the words for a server's code: the
  action's own for that code, else the ones every action shares, else the
  action's general sentence (D-444). The session logs the code of every error
  frame. Codes with dedicated flows: `SERVER_BUSY` (silent wait),
  `RATE_LIMITED` (cooldown), `REQUEST_TIMEOUT` (request failed, not applied),
  `SESSION_REPLACED`, `protocol_epoch_unsupported`, `NOT_KEY_HOLDER` (voice
  state resync).

---

## 6. Error model

### 6.1 Types per layer

Each crate has its own `thiserror` enum; errors are typed until the UI turns
them into text. No `String` errors across crate boundaries; no `anyhow` outside
`xtask` and tests.

| Layer | Errors | Where |
| --- | --- | --- |
| proto | `DecodeError` (no payload content) | `crates/owncord-proto/src/error.rs` |
| text | none (parsers are total: bad input becomes plain text) | |
| crypto | `CryptoError` | `crates/owncord-crypto/src/error.rs` |
| transport | `TransportError` | `crates/owncord-transport/src/error.rs` |
| persist | `PersistError` | `crates/owncord-persist/src/error.rs` |
| platform | `PlatformError` (the keychain's) | `crates/owncord-platform/src/secrets/keychain.rs` |
| core | `SessionError`, `ApiError` | `crates/owncord-core/src/error.rs` |
| voice-api | `VoiceError` | `crates/owncord-voice-api/src/output.rs` |
| client | `ClientError`, `DmError`, `PrivacyError`, `ProfileEditError`, ... | `crates/owncord-client/src/error.rs` |

`PinRejected` comes from the verifier as a typed rustls error that the
transport finds by walking `Error::source()`; there is no shared "last
handshake" state.

### 6.2 What reaches the user

- The UI turns a typed error into words from its text tables; a server's error
  code goes through `refusal()` (section 5.6). Raw server strings are shown only
  after sanitising (control and bidi characters removed, length capped) and
  only where the protocol defines them as user text (ban reasons, notices).
- Certificate, auth, epoch and ban outcomes have dedicated screens, not toasts.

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
  and up to 32 calls of the stack in the log, flushes, then defers to the
  default hook. A call is a file and an offset, which the symbols beside a
  release turn into a line (D-365). One on the GPUI thread goes into the run's
  file as well, for the report. Secrets are `Secret<T>`, so a panic message
  cannot contain one, and the hook cuts off the value some messages end with.
- A panic while a session reads one frame ends the connection as one that
  cannot be read. The next one starts from the full state, and the screen is
  told all of it: half of a change may have reached the state. A panic anywhere
  else in the session's task ends the session, and the server's page says the
  connection stopped and offers to try again.
- A panic in another tokio task surfaces as `JoinError`; its owner treats it as
  a failure of that subsystem (voice leaves with an error).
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
  server. Section 2.4 names the checks.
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
- **NET-2** Plain HTTP only to loopback IP literals, and only where a test asks
  for it (`AddrPolicy`): the app itself always speaks TLS.
- **NET-3** Byte caps: WS 2 MiB (`ready` and `auth_ok` 32 MiB); REST per route, read by streaming
  (`Content-Length` then a counting reader).
- **NET-4** Bounded queues everywhere (section 3.3).
- **NET-5** Checked or saturating arithmetic on every wire counter.
- **NET-6** Server strings are plain text: control characters stripped, length
  capped, bidi isolated.
- **NET-7** Timeouts on connect, handshake, auth reply, each REST call (a
  `GET` idle and total), each download (idle and total), LiveKit connect,
  keychain calls.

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
  explanation; an opt-in sealed-file fallback with a visible warning, offered at
  the sign-in and at the join of a call (D-516).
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
  6, quotes 2, depth counter); no backtracking regex on user text.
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
  at most six marks on a letter. Editing and copying use the text as sent.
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
  Of the servers a media server names to help a call, only relays are used (D-507).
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
  public fingerprints, type names, close codes, the system's version, the
  desktop, the graphics card, and offsets in a program's file.
- **LOG-3** Redaction by type: secret- and content-bearing types have
  hand-written `Debug`.
- **LOG-4** Peer strings logged escaped and truncated.
- **LOG-5** Release level `info`; one facade (`tracing`); the `log` output of
  LiveKit and libwebrtc is bridged into `tracing` with those targets capped at
  `warn` (the signal URL carries the access token).
- **LOG-6** A lost connection, a failed request and a reply that cannot be read
  are one line each, with the reason and without ids, names or text (D-557).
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
  coalesced timer for relative timestamps. A test asserts that no frames are
  drawn while idle (B7, `app/owncord-app/tests/idle_frames.rs`).
- **UI thread receives ready data.** Parsing, reducing, markup parsing, image
  decode and E2EE happen off the UI thread; deltas are applied once per wake
  with an event-boundary work cap (B13).
- **Message list.** GPUI `list`/`ListState` (variable height), anchored by
  `(message_id, offset)`, tail-follow at the bottom, prepend without jumps.
  GPUI's `ListState` keeps the measured row heights, and rows that change are
  measured again; image rows reserve their final size from attachment
  dimensions. Markup parsed once per `(message_id,
  edit_version)` into `Arc<RichText>`; highlighting lazy and capped. Resident
  window 500 rows per open conversation (2,000 while scrolling history); recent
  channel cache of 100 rows for 8 channels, stale-marked (4.8).
  `owncord_ui::MessageList` maps the window's `ListChange`s onto the
  `ListState` (rows in place become remeasures, G-220; a folded run is one
  item, D-571), keeps the anchor by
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
  (`owncord_ui::link_to_open`), and a link the policy says to confirm opens
  only once the reader agrees in the leaving window (`feat-chat`
  `views/leaving.rs`). A click inside a closed spoiler
  opens it; once open, the link or chip under it acts. Spoilers the reader
  opened are kept per message for the open window.
- **Images.** `ImageStore`: request de-duplication, fetch limits (6 per server,
  16 global), what the last draw asked for first and nothing that no draw asks
  for any more (D-575), decode to display size,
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
- **Measurement.** `tracing` spans, counters, and the example programs of
  `owncord-app`: `scroll` and `budgets` (feature `bench`) and `measure`.
  B5 runs as `scroll`: the real shell over a 10,000-message `owncord-bench`
  channel, wheel events injected through `Window::dispatch_event`, and GPUI's
  own `FrameTiming` (draw start and end, per-phase time) read through
  `FrameTimingCollector`, so we keep no frame recorder of our own. The `Perf`
  workflow runs it under Xvfb and lavapipe nightly and on PRs that touch what it
  measures, and fails above a CPU-side draw p99 of 6 ms nightly and 8 ms on a
  PR (D-460).

---

## 9. Media architecture

### 9.1 Engine

One engine for both OSes: the LiveKit Rust SDK with prebuilt libwebrtc, in
`owncord-voice`, behind `trait VoiceEngine` (`owncord-voice-api`). It started from
the Linux native voice modules of the current client, copied with source path and licence header, stripped of the
command layer. Windows uses the same code with Windows device and capture
backends.

LiveKit version: `livekit =0.13.0` (D-07). Shared music and share sound need stereo, which 0.13.0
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
  `Route` is a typed enum (`Connect`, `Server { session }`,
  `Channel { session, channel }`); the panels, DM popups and the settings window
  are separate fields, not routes. A forum is a channel route whose content is not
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
  tokens, caret-anchored popups) and `VoiceParticipantRow`.
- `ComposerEditor` builds on gpui-kit's input (IME through
  `EntityInputHandler`).

### 10.4 Theming

- `ThemeTokens`: semantic colours, radii, spacing, typography scale, density,
  motion durations, elevation; mapped onto gpui-kit's theme once.
- Built-in themes ported as token tables (Gunmetal is the default, as for new
  installs of the current client; plus dark, midnight, light, neon-glow);
  custom theme import compatible with the current client's custom theme data;
  accent contrast clamping ported with its test vectors.

### 10.5 i18n

- English only today. The texts are typed keys declared with their English by
  the `keys!` macro, one file per area under `app/owncord-ui/src/text/` (D-35,
  D-442).
- Components accept `Text` (key plus arguments) for UI text and `UserText` for
  user content, so "no literal UI strings" is type-enforced.
- Dates, times and numbers are written as the user's region does (D-238), in
  `owncord-viewmodel`.

### 10.6 Settings

- `SettingsStore` in `owncord-client` is authoritative: tokio side, one `watch`
  per key group, persisted through `owncord-persist`.
- One registry (`owncord_client::settings::registry`, `SettingDef`) declares
  every setting once: key, type, default,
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

- In-app shortcuts are GPUI actions with key contexts: the sign-in screen,
  the server shell, overlays, settings, the shortcut list, the call view and its
  pop-out each have their own. The table of shortcuts is
  `app/features/feat-settings/src/keybinds.rs` (D-148).
- Global shortcuts (push-to-talk, mute, deafen) go through platform backends:
  polling on Windows and X11, the GlobalShortcuts portal on Wayland.
- Every action is reachable by keyboard; a focus-order test covers each screen.

### 10.8 Feature organisation

```
app/features/feat-xyz/
  src/lib.rs            index and the one entry function
  src/actions.rs        XActions, the trait the app implements
  src/key_bindings.rs   key actions and bind_keys
  src/<screen>.rs       one file per screen
  src/<screen>/         its parts
  tests/<subject>.rs    tests per subject
```

New code follows this; older files move there step by step (the layout rules are
in section 2.2).

Business rules live in `owncord-core` and `owncord-client`; views are thin.
Features never import each other.

### 10.9 Design decisions (look, not structure)

Decided screens are in [`design.md`](design.md) and [`design/`](design/). The
first ones (UI-01 to UI-34) cover: sign-in and
saved servers, two-factor step, certificate prompts, icons (Lucide), fonts
(Inter and JetBrains Mono, bundled), times and dates, loading, empty and
offline states, server tab overflow, the search field, narrow-window folding,
voice panel, DM tabs, member list and user bar; and for phase 2 the settings
window, profile editing, log out, attachments, link previews, external content,
image viewer, uploads, GIFs, message actions, replies, reactions, edit and
delete, pins, autocomplete, threads, search results and filters, and the
first-run import.

---

## 11. Persistence

### 11.1 What is stored where

| Data | Location | Format | Protection |
| --- | --- | --- | --- |
| Tokens, remembered passwords, identity private keys, outbox sealing keys | OS keychain, service `com.owncord.native` | keychain entries | OS; read-back verified |
| Settings (global, per server, per account, per channel), keybinds | `<config>/settings.json` | versioned JSON | owner-only; no secrets |
| Server profiles, and what removed ones left (KEY-6) | `<config>/profiles.json` | versioned JSON | owner-only |
| Window place and layout (D-233) | `<config>/layout.json` | versioned JSON | owner-only |
| Notification levels and mutes per server | `<config>/notifications.json` | versioned JSON | owner-only |
| Sites whose links open without asking | `<config>/trusted_sites.json` | versioned JSON | owner-only |
| Whether the one-time import was answered, and which servers' unsent text still waits | `<config>/import.json` | versioned JSON | owner-only |
| The mark of a start on a picked graphics card | `<data>/graphics-card.try` | one file | owner-only |
| Downloads of an update | `<cache>/updates/` | files | checked before use (section 13) |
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
| Where unfinished saves lie (D-155) | `<data>/parts/` | one path each | owner-only, gone with the part file |
| Logs, crash records | `<data>/logs/` | rolling text | owner-only, redacted |
| The run in progress and its native crash (D-353) | `<data>/logs/run.json`, `<data>/logs/crash.txt` | JSON, one line | owner-only, no names |

Directories come from `directories` (`%APPDATA%\OwnCordNative`,
`%LOCALAPPDATA%\OwnCordNative`, XDG dirs with `owncord-native`). None are
shared with the current client. Only pins, notification choices, the layout
and call volumes are keyed by server alone; all but the pins go when the user
removes the server.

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
speaker and camera choices stay behind. The servers an import adds keep their
choice for content from other sites, their place among the tabs with its folder,
and their folded groups; their unsent text comes at the first sign-in (D-180).

---

## 12. Testing and review architecture

| Layer | Tool | Runs |
| --- | --- | --- |
| Unit | `cargo nextest`, tokio paused time for every timer | every PR, both OS |
| Property | `proptest` (addresses, envelopes, markup, seq handling, delta merge vs unmerged, backoff bounds, pin store model) | PR (256 cases), nightly (10k) |
| Settling | Random walks on the fake server (messages, marks, DMs, another device, cuts, restarts), then the session that stayed next to a fresh sign-in of the same account (`owncord-core/tests/settles.rs`) | PR (30 fixed seeds), nightly (2,000 new ones) |
| Concurrency | A property test for the accumulator; fake-server interleaving tests | every PR |
| Protocol contract | Fixture replay (decode, type flips, c2s key sets, coverage meter) | every PR |
| Session | Scripted fake server through the real session: fresh connect, resume, replay with stalled reducer (500 sequenced frames, socket cut, every seq applied once; once with `replay_source: "buffer"` and once with `"none"` and a lower server seq), cseq gap and first cseq, `SERVER_BUSY`, `server_restart`, self-replace, auth failure, epoch refusal, wake, half-open, oversize frames, focus during reconnect, outbox across resync, teardown during in-flight `voice_token` | every PR |
| Integration | Real OwnCord server built at the pinned commit, one per test (`owncord-realserver-tests`, `scripts/realserver.sh`, D-32): TLS pin flow, sign-in with TOTP, fan-out, resume after a cut, call ownership across devices, teardown with an in-flight `voice_token`, a used account and the recorded shapes the fake is held to (D-262); at the end of a scenario each device still connected is compared with a fresh sign-in (`harness/settled.rs`) | PR (Linux); nightly three passes at the pin plus one against OwnCord `dev` head |
| Voice | E2EE golden vectors (PR); local LiveKit join with synthetic audio (path-filtered); interop with the current client and call-move between the two clients, both ways, Linux and Windows (`tests/interop`, `.github/workflows/interop.yml`, D-58: path-filtered PR, nightly, manual gate) | as listed |
| Wired | The app's own actions over a running client, with a fake server and a fake voice engine; a guard names an action no test calls (`app/owncord-app/tests/wired/`, D-558) | every PR |
| UI | `#[gpui::test]`: wiring, keyboard paths, list virtualisation counters, VisiblePanes derivation | every PR |
| Visual | Golden screenshots on lavapipe, perceptual diff | off until the first release (D-461) |
| Fuzz | markup, server frames, pictures, voice clips, pages of other sites, themes, deep links (`crates/owncord-text/fuzz`, `fuzz/`; D-461) | PR corpus replay (markup); nightly |
| Mutation | `cargo-mutants` sharded, score ratchets | off until the first release (D-461) |
| Perf and memory | the scroll benchmark (`app/owncord-app/examples/scroll.rs`, perf.yml); `budgets.rs` beside it and `scripts/measure-b3.sh`; `scripts/measure.sh` and `measure.ps1` (B1, B2, B7 on a release build, 10 min) | scroll gate on PRs that change the app or a crate (D-460); nightly release-build measurements on Linux and Windows runners (software rendering; those that hardly move are held to `budgets.json`); release manual |

CI: one aggregator check `ci-ok` requires fmt, clippy and tests on Linux and
Windows (with the patched crates' tests), the short checks in one job
(cargo-deny, cargo-shear, the xtask checks, the rules in `rules/`, copied code,
the protocol copy, workflow and script lint, secret scan), the real-server
scenarios, and the performance gate and voice interop when their paths changed
(D-460). The goal is under 20 minutes for a PR; D-551 has the times and what the
build cache is for. Coverage floors, the quarantine list, the mutants score and
the minimum Rust version job are off until the first release (D-461).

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
  (D-400); one shared setup, and a build cache saved only from `main` for the
  jobs a PR waits for (D-551); each job that needs libwebrtc downloads it and
  checks its SHA-256. The nightly run has the property tests with 10,000 cases,
  2,000 new walks (`settles.rs`), the real-server scenarios at the pinned commit
  and at OwnCord's `dev` head, advisories against an unlocked lockfile, fuzzing
  and the measurements. Voice
  interop is its own workflow (`interop.yml`); packaging and the update
  rehearsal are `packages.yml` (weekly and on PRs that touch them). A red run on
  main or on a schedule opens an issue.
- **Supply chain.** Actions pinned by SHA with `permissions: {}`; tools through
  `taiki-e/install-action`, `go install` and `cargo install`; Dependabot weekly
  with a cooldown, grouped, without major versions (GPUI, gpui-kit and LiveKit
  bumped by hand; D-551); `cargo auditable` builds; CycloneDX SBOM plus a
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
  - an update can be offered to a percentage of installs
    (`offer-update.yml`).
- **Signing.** Build and sign are separate jobs; the build job has no secrets;
  secrets only in a `release` environment restricted to `v*` tags with a
  required reviewer. Authenticode per O-11; minisign on every asset; signed
  tags.

---

## 14. Phased roadmap

The spike and the first phases are over; their plan is in
`docs/history/spike-plan.md`. What the current client has and this one still
lacks is in `docs/parity.md`.

### Phase 5: release readiness

Packaging, updater with rehearsal, signing, staged rollout, mirror hosts,
signed apt repository, Flatpak, import from the current client, decode
isolation if needed, video path A or C if measurements and upstream APIs allow,
soak and release perf gates, beta channel. Exit: beta release; GA after a beta
period with no open crash-class defects.

---

## 15. Decisions

### 15.1 Decisions log

Every decision is a file of its own, `docs/decisions/D-NNN.md`
(`docs/decisions/README.md` gives the format).

### 15.2 Maintainer decisions (2026-12-16)

Each was put to the maintainer with the trade-off shown; the recommendation
was chosen in every case and is now binding.

| ID | Question | Decision | Trade-off accepted |
| --- | --- | --- | --- |
| O-02 | Several servers live at once, and is B3 a gate? | Several live sessions, one `ServerSession` per profile, on condition that B3 holds; B3 is the gate for it (revised 2026-12-22; until then one live session and B3 non-gating) | Memory and test cost for unread marks and notices from every server |
| O-03 | Coexistence and migration with the current client | Side by side; one-time import of profiles, pins, settings; new voice identity key | Peers see "new key" once vs copying a private key between apps |
| O-04 | Installer and updater tooling | (Replaced in part by D-364: no cargo-packager.) cargo-packager plus own updater; revisit Velopack if update size hurts | Known trust model vs delta updates |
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

---

## 16. Gotchas policy

The files in `docs/gotchas/` record every problem met during the work so nobody
solves it twice. An entry is `docs/gotchas/G-NNN.md` with a `#` title, and may
end with an `- Area:` line. Format per entry:

```
# G-NNN Short title
- Symptom: what you see (error text, behaviour).
- Cause: why it happens.
- Fix: what to do (or the workaround and its exit condition).
- Date: YYYY-MM-DD (found); Status: open | workaround | accepted | resolved (date).
- Refs: crate versions, files, links (optional).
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

The port of the current client's Rust modules is done. A copied file names its
source path in a comment at the top.

---

## 18. Developer setup

- **Toolchain:** `rustup` reads `rust-toolchain.toml`. Windows: MSVC build tools
  and the Windows SDK (`fxc.exe` for GPUI shaders); enable long paths. Linux:
  the GPUI packages (xkbcommon, wayland, vulkan loader, xcb, fontconfig,
  freetype, dbus, glib), the GStreamer headers (`libgstreamer1.0-dev`,
  `libgstreamer-plugins-base1.0-dev`), which `owncord-platform` and everything
  above it need (D-282), and `libsecret`/a running Secret Service for keychain
  tests.
- **Voice builds:** `scripts/webrtc-toolchain.sh` fetches the pinned prebuilt
  libwebrtc, verifying its SHA-256, installs clang 21 and the glib, ALSA and
  GStreamer headers on Linux, and prints the environment (`LK_CUSTOM_WEBRTC`,
  compiler variables); Windows uses the `+crt-static` rustflags in
  `.cargo/config.toml`. `owncord-voice`, `owncord-app` and `tests/interop` need
  it.
- **Local server:** `scripts/realserver.sh build` builds the OwnCord server at
  the pinned commit and `scripts/realserver.sh test` runs the scenarios against
  it, one fresh server and LiveKit per test (D-32).
- **No plain HTTP for local work:** a local server is reached over HTTPS like
  any other (NET-2); the app asks about its own certificate once.
- **Checks** before a push: `cargo fmt --all -- --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace` (or
  `cargo test`), `cargo xtask`, `scripts/check-rules.sh` (Node) and
  `scripts/check-copies.sh` (Node and jq, which Git for Windows lacks). And when
  you changed
  - dependencies: `cargo deny --all-features --locked check` and `cargo shear
    --deny-warnings`;
  - a workflow or a script: `actionlint`, `zizmor .github/workflows/
    .github/actions/` and `shellcheck`;
  - a patched crate: `bash patches/verify.sh`;
  - a link in a comment: `cargo doc` with the flags of `ci.yml`.

  CI runs all of these, and gitleaks.
- **Logs:** `OWNCORD_LOG=debug` raises our targets; LiveKit and libwebrtc stay
  capped at `warn` unless `OWNCORD_LOG_MEDIA=1` is also set on a development
  build.
