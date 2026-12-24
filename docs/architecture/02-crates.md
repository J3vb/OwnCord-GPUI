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
it receives typed, validated, bounded values (rule B-1).

## 2.2 Repository layout

```
Cargo.toml                 workspace, [workspace.dependencies]
rust-toolchain.toml        pinned toolchain (the app's toolchain)
deny.toml  clippy.toml  .config/nextest.toml  .cargo/  .github/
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
  owncord-testutil/        dev: fixture loader
  owncord-testserver/      dev: scripted fake server
  owncord-realserver-tests/ dev: scenarios against the real server at the pinned commit
  owncord-bench/           dev: the message mix and the memory and tick counters of measurements
app/                       GPUI and gpui-kit live only here
  owncord-bridge/          L4  tokio runtime global, spawn bridge, event pump, mailbox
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
2. `cargo xtask check-egress` fails if `reqwest::Client`, `ClientBuilder`,
   `connect_async`, `TcpStream::connect`, `UdpSocket::bind`,
   `rustls::ClientConfig` or `Room::connect` appears outside
   `owncord-transport` and the voice room module (TLS-1); if a web view is used
   outside `owncord-platform::player`, or that is opened outside the app's
   `youtube.rs` (D-456); and if an `img()`
   call is given a literal or `format!` text with a `scheme://` (IMG-7).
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
   `Runtime::block_on`, `Handle::block_on`, `futures::executor::block_on`,
   `std::thread::sleep`, `image::load_from_memory*`, `PngDecoder::new`,
   `WebPDecoder::new`,
   `image::ImageReader::with_guessed_format`, `gpui::App::set_http_client`;
   plus `std::fs::*` in `app/` crates. Exceptions use
   `#[expect(..., reason = "...")]` with a tracking id.
6. `cargo xtask check-limits`: the length of files and functions, and how
   branched a function may be. Older code over a limit is on a list that only
   shrinks (D-550).
7. Everything under `crates/` except `owncord-voice` builds and tests without
   GPUI system libraries, without libwebrtc and without a GPU.
