# 2. System context and crate layout

## 2.1 System context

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

## 2.2 Repository layout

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
  owncord-speech/          L0  whether a microphone hears a voice (Silero VAD)
  owncord-voice-api/       L1  VoiceEngine trait, VoiceDirective/VoiceInboundEvent/VoiceOutput, VoiceOwner
  owncord-transport/       L1  the only crate that opens network connections
  owncord-persist/         L1  atomic files, versioned documents, paths
  owncord-platform/        L1  thin OS adapters: the only crate with unsafe and OS API crates
  owncord-desktop/         L2  safe logic over platform adapters (notifications, tray, games, music, idle, ...)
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
docs/                      the design and the records; docs/README.md is the index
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

## 2.3 Crate responsibilities

What a crate owns and what it never does is written at the top of its
`src/lib.rs`. It is not repeated here. A feature crate never depends on another
feature crate or on `gpui-kit`, and reaches the `crates/` only through what
`owncord-client` re-exports.

## 2.4 Dependency rules (CI-enforced)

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
11. `cargo xtask check-words`: every text on screen is one of the current
    client, letter by letter. The ones that are not are on a list that only
    shrinks, apart from texts for things the current client does not have
    (D-713).
