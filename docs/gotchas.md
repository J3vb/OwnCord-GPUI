# Gotchas

Problems met while building this client, so nobody solves them twice.
Format and rules: `docs/architecture.md` section 16. Newest entries at the end.
Neutral, factual wording only: this repository is public.

---

## Libraries and versions

### G-001 gpui-component was restructured and renamed to gpui-kit
- Symptom: docs and examples point at `gpui-component` and an older repo; it is unclear which crate works with gpui 0.3.
- Cause: the project now lives at `longbridge/gpui-kit` with three crates: `gpui-kit` (umbrella, re-exports gpui), `gpui-base` (behaviour) and `gpui-component` (styled widgets), all 1.0.0 (2026-12-14). It shipped a breaking minor every week before 1.0.
- Fix: depend only on `gpui-kit =1.0.0` (default features off, which also drops `web-threads`; then `gpui-pre`, `component`, `assets`, `x11`) and only from `owncord-ui`. It pins `gpui =0.3.0` and `gpui_platform =0.3.0` itself. Upgrade in dedicated PRs.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: crates.io `gpui-kit` 1.0.0.

### G-002 gpui 0.3 moved the platform into gpui_platform
- Symptom: gpui 0.2 examples do not compile; `App::new()` style entry points are gone.
- Cause: gpui 0.3.0 split platform code into `gpui_platform` (features `font-kit`, `wayland`, `x11`); the entry point is `gpui_platform::application().run(...)`.
- Fix: pin `gpui` and `gpui_platform` to the same exact version and upgrade them together; enable both `wayland` and `x11` on Linux.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: gpui 0.3.0 README.

### G-003 Community bridge and tray crates are tied to gpui 0.2.2
- Symptom: adding `gpui-tokio-bridge` 0.1.0 or `gpui-tray` 0.3.0 pulls a second gpui version or fails to resolve.
- Cause: both depend on `gpui ^0.2.2`, which does not unify with 0.3.0.
- Fix: own bridge in `owncord-bridge`; tray through `tray-icon` (ksni backend on Linux) in `owncord-platform`. Re-check when those crates publish 0.3-compatible releases.
- Date: 2026-12-16; Status: workaround.
- Refs: crates.io `gpui-tokio-bridge` 0.1.0, `gpui-tray` 0.3.0.

### G-004 Tokio futures polled on GPUI executors panic or hang
- Symptom: "there is no reactor running, must be called from the context of a Tokio 1.x runtime", or a future that never completes.
- Cause: GPUI's foreground and background executors are not tokio. reqwest, tokio-tungstenite, tokio timers and the LiveKit SDK need a tokio reactor.
- Fix: run such futures on the app's tokio runtime through `owncord-bridge::spawn_tokio`; never touch a GPUI entity from a tokio thread.
- Date: 2026-12-16; Status: resolved by design.
- Refs: gpui 0.3.0 `src/app.rs`; LiveKit README ("Tokio is required").

### G-005 GPUI's default HTTP client fetches nothing
- Symptom: `img("https://...")` stays empty.
- Cause: GPUI ships a stub `HttpClient` unless the app sets one.
- Fix: do not use GPUI's HTTP path for content and never call `App::set_http_client` (clippy-banned). `ImageStore` fetches through the pinned transport, decodes under limits and hands GPUI a render image.
- Date: 2026-12-16; Status: resolved by design.

### G-006 GPUI's retain-all image cache is not bounded
- Symptom: memory grows while scrolling image-heavy channels.
- Cause: `RetainAllImageCache` keeps images until cleared.
- Fix: own byte-bounded LRU caches in `ImageStore`.
- Date: 2026-12-16; Status: resolved by design (verify against the pinned gpui source).

### G-007 AccessKit cannot be turned off in gpui 0.3
- Symptom: AccessKit crates appear in the build and binary.
- Cause: it is a non-optional dependency of gpui 0.3.0 and its platform crates.
- Fix: accept the compile-time and size cost; we write no AccessKit code.
- Date: 2026-12-16; Status: accepted.

### G-008 Optional GPUI git patches are not inherited
- Symptom: Linux idle-callback starvation or an EGL panic that GPUI's README says a patch fixes.
- Cause: GPUI suggests `[patch.crates-io]` git forks of `calloop` and `khronos-egl`; Cargo ignores `[patch]` sections of dependencies.
- Fix: only if we hit the bug, add the patch to our workspace `Cargo.toml`, allow the git source in `deny.toml` with a pinned rev, and record it here.
- Date: 2026-12-16; Status: open (not adopted).

### G-009 tokio-tungstenite's rustls feature is internal
- Symptom: the only rustls-without-provider feature is named `__rustls-tls`.
- Cause: it is an internal feature, not a stable API.
- Fix: pin `tokio-tungstenite` exactly and re-check the feature on every bump.
- Date: 2026-12-16; Status: workaround.

### G-010 GPUI keeps every render image until it is dropped explicitly
- Symptom: memory and atlas usage grow steadily while a video tile plays.
- Cause: each `RenderImage` gets a new image id and its own atlas entry; replacing it in the element tree does not free the old one.
- Fix: release the previous frame's image with `Window::drop_image` when a new frame is shown (video path B).
- Date: 2026-12-16; Status: resolved by design.
- Refs: gpui 0.3.0 `RenderImage`, `Window::drop_image`.

### G-011 GPUI enables many `image` crate formats through feature unification
- Symptom: `image::load_from_memory` decodes formats outside our allowlist (TIFF, BMP, ICO, ...).
- Cause: Cargo unifies features; gpui's own `image` dependency turns on many decoders, so our feature list cannot narrow them.
- Fix: sniff the format from magic bytes and call the format-specific decoder crates; `image::load_from_memory*` and `ImageReader::with_guessed_format` are clippy-banned.
- Date: 2026-12-16; Status: resolved by design.

### G-012 livekit-net's WebSocket and HTTP hooks are process-global, first registration wins
- Symptom: a second `set_ws_client`/`set_http_client` call has no effect.
- Cause: livekit-net 0.2.0 stores one client of each kind for the whole process; the first registration wins and later ones are ignored.
- Fix: register both once at startup, before any `Room::connect`, with clients that look up the pin per host; assert `has_ws_client() && has_http_client()` before each join.
- Date: 2026-12-16; Status: resolved by design.
- Refs: crates.io `livekit-net` 0.2.0.

### G-013 livekit-net brings its own reqwest and tokio-tungstenite lines
- Symptom: `cargo tree` shows reqwest 0.12 and tokio-tungstenite 0.29 next to our 0.13 and 0.30.
- Cause: livekit-net 0.2.0 depends on the older lines.
- Fix: accept the duplicates while their TLS features stay off (they never dial by themselves once the hooks are registered); `cargo-deny` lists them as known duplicates; re-check on every LiveKit bump.
- Date: 2026-12-16; Status: accepted (re-check per bump).

### G-014 tray-icon pulls GTK by default on Linux
- Symptom: the Linux build needs GTK and libappindicator development packages.
- Cause: tray-icon's default features select the GTK/libappindicator backend.
- Fix: `default-features = false` with the `ksni` (StatusNotifierItem over D-Bus) backend; `gtk` is banned in `deny.toml`.
- Date: 2026-12-16; Status: resolved by design.

## TLS and crypto

### G-015 The rustls ring provider is deprecated
- Symptom: `rustls::crypto::ring::default_provider()` warns `deprecated since 0.23.48: no support for post-quantum algorithms`; `clippy -D warnings` fails.
- Cause: rustls 0.23.48+ deprecates the ring provider; the default is aws-lc-rs with post-quantum key exchange preferred.
- Fix: use the aws-lc-rs provider, installed once with `CryptoProvider::install_default`; ban the other provider in `deny.toml`.
- Date: 2026-12-16; Status: resolved by design (subject to G-014).

### G-016 aws-lc-sys next to libwebrtc's embedded BoringSSL (link risk)
- Symptom (possible): duplicate symbol or link errors when the app links both, especially on Windows with `+crt-static`.
- Cause: the prebuilt libwebrtc static library embeds BoringSSL; aws-lc-sys is also derived from BoringSSL. aws-lc-sys prefixes its symbols per version, which should prevent clashes, but this is unproven for our combination.
- Fix: a link-probe CI job builds a binary with gpui-kit, livekit, rustls (aws-lc-rs) and rusqlite on both OS. If it fails: the ring provider for TLS only (deprecation allowed in one place with a tracking id) and RustCrypto (`p256`, `hkdf`, `aes-gcm`) for voice E2EE, never ring (see the ring ECDH entry below).
- Date: 2026-12-16; Status: open.

### G-017 WebCrypto ECDSA signatures are P1363, not DER
- Symptom: announce signatures from the current client fail to verify, or ours fail on their side.
- Cause: WebCrypto produces fixed 64-byte `r||s`; several Rust APIs default to ASN.1 DER.
- Fix: use the fixed-length (`*_FIXED`) signing and verification algorithms; golden vectors cover both directions.
- Date: 2026-12-16; Status: resolved by design.

### G-018 livekit-client derives the frame key from the base64 text of the room key
- Symptom: both sides connect but hear nothing; decrypt failures.
- Cause: the shared key material is the UTF-8 bytes of the padded standard base64 string, not the decoded 32 bytes.
- Fix: pass the base64 text bytes to the LiveKit key provider; golden vector in `owncord-voice/testdata`.
- Date: 2026-12-16; Status: resolved by design.

### G-019 ring's ECDH private key is single-use
- Symptom: a second agreement with the same per-join key fails to compile or panics at the second use.
- Cause: ring's `agree_ephemeral` consumes the `EphemeralPrivateKey`; voice E2EE derives one shared secret per peer from the same per-join key.
- Fix: aws-lc-rs `agreement::PrivateKey` (reusable), or RustCrypto `p256` as the fallback.
- Date: 2026-12-16; Status: resolved by design.

### G-020 ring can reach the tree through LiveKit's dependencies
- Symptom: `cargo tree -i ring` is not empty although our crates never name it.
- Cause: transitive dependencies of the LiveKit SDK may enable it.
- Fix: ban only the rustls `ring` feature in `deny.toml`; the link probe reports whether the crate itself can be banned.
- Date: 2026-12-16; Status: resolved (2026-12-16): with `livekit =0.13.0`, `ring` reaches the graph only as a build dependency of `webrtc-sys-build` (the libwebrtc downloader); `cargo tree -e normal -i ring` is empty for both targets. `deny.toml` excludes that build tool and bans the crate (G-043).

## LiveKit and media

### G-021 The LiveKit SDK aborts the process on an out-of-ring key index
- Symptom: process abort when setting a key.
- Cause: the SDK aborts upstream for a key index outside its key ring.
- Fix: validate the slot (0 or 1) before every key provider call.
- Date: 2026-12-16; Status: resolved by design.

### G-022 Wayland screen capture needs a GLib main loop
- Symptom: the screen-share portal dialog never appears or never returns on Wayland.
- Cause: libwebrtc's PipeWire capturer completes xdg-desktop-portal D-Bus calls on a GLib main context; GPUI runs no GLib loop.
- Fix: enable the `glib-main-loop` feature of `libwebrtc` (re-exported by `livekit`) on Linux when screen share lands; verify in a GPUI process.
- Date: 2026-12-16; Status: open (phase 3).

### G-023 LiveKit on Windows needs a static CRT
- Symptom: link failures for the `x86_64-pc-windows-msvc` target.
- Cause: the prebuilt libwebrtc is built with the static CRT.
- Fix: `.cargo/config.toml`: `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]`. Verify GPUI links with it (link probe).
- Date: 2026-12-16; Status: open (verify in link probe).

### G-024 webrtc-sys downloads libwebrtc at build time
- Symptom: builds fail without network; CI caches can hold unverified archives.
- Cause: `webrtc-sys-build` downloads a prebuilt archive from the SDK's GitHub releases (tag tied to the crate version).
- Fix: pin the archive and its SHA-256, provide it through `LK_CUSTOM_WEBRTC` from a verified download or cache; release jobs never restore caches.
- Date: 2026-12-16; Status: open (toolchain script to port).

### G-025 The LiveKit Rust SDK has no stereo publish option
- Symptom: screen-share audio arrives mono.
- Cause: the SDK does not set the stereo track feature, so the server negotiates mono Opus.
- Fix: carry a small vendored patch adding a stereo publish option when screen-share audio lands; re-base it on every LiveKit bump; offer it upstream. Not needed for voice.
- Date: 2026-12-16; Status: open (phase 3).

### G-026 Linux builds with libwebrtc need clang >= 21
- Symptom: C++ glue fails to compile with the distribution's default clang.
- Cause: the prebuilt libwebrtc uses its hermetic libc++ and needs a recent clang; on ubuntu-22.04 the LLVM `libunwind-14-dev` package conflicts with `libunwind-dev`.
- Fix: install clang 21 from apt.llvm.org and remove the conflicting package first (toolchain script).
- Date: 2026-12-16; Status: open (toolchain script to port).
- Refs: webrtc-sys 0.4.0 `build.rs` compares the clang major with the floor of the archive's libc++ and stops with "requires clang 21 or later"; the link-probe workflow installs clang 21 from apt.llvm.org with the signing key pinned by fingerprint.

## Platform

### G-027 Keyring without a platform store silently uses memory
- Symptom: "remember me" works until restart.
- Cause: the keyring crates fall back to an in-memory mock when no platform store is compiled in.
- Fix: depend on `keyring-core` plus the named store crate per target; a test writes, drops, re-opens and reads back on each CI OS.
- Date: 2026-12-16; Status: resolved by design.

### G-028 No Secret Service on minimal Linux desktops
- Symptom: keychain calls fail on headless or minimal desktops.
- Cause: no GNOME Keyring or KWallet running, or a locked collection.
- Fix: default to "do not remember" with an explanation; optional sealed-file fallback with a visible warning.
- Date: 2026-12-16; Status: resolved by design.

### G-029 global-hotkey has no Wayland support
- Symptom: global push-to-talk does nothing on Wayland.
- Cause: `global-hotkey` supports Windows and X11 only.
- Fix: GlobalShortcuts portal through `ashpd` on Wayland (supported compositors only), window-focused keys otherwise.
- Date: 2026-12-16; Status: resolved by design.

### G-030 tray-icon and global-hotkey need a Win32 message loop on their thread
- Symptom (possible): tray menu or hotkey events never arrive on Windows.
- Cause: both deliver through the message loop of the creating thread.
- Fix: create them on the GPUI main thread, which runs a message loop; verify delivery in lane D.
- Date: 2026-12-16; Status: open (verify).

### G-031 Stock GNOME has no tray
- Symptom: no tray icon on default GNOME.
- Cause: GNOME has no StatusNotifierItem host without an extension.
- Fix: document it; never make the tray the only way to reach a function (close-to-tray falls back to minimise).
- Date: 2026-12-16; Status: accepted.

### G-032 Programs launched from an AppImage inherit its environment
- Symptom: the browser or file manager opened from the app crashes or loads wrong libraries.
- Cause: the AppImage runtime sets library and data paths that leak into child processes.
- Fix: launch external programs with the bundle paths removed from the environment.
- Date: 2026-12-16; Status: resolved by design.

### G-033 GPUI Windows builds need fxc.exe
- Symptom: shader compile step fails on Windows.
- Cause: `gpui_renderer_d3d11` compiles HLSL with `fxc.exe` from the Windows SDK.
- Fix: install the Windows SDK (present on GitHub's Windows runners); `GPUI_FXC_PATH` for unusual setups.
- Date: 2026-12-16; Status: resolved.

### G-034 A locked Secret Service collection blocks keychain calls on an unlock prompt
- Symptom: reading a saved token hangs until the user answers a system dialog.
- Cause: GNOME Keyring and KWallet show an unlock prompt and the D-Bus call waits for it.
- Fix: keychain calls on the blocking pool with a 10 s timeout, a "waiting for keyring" state, and never on the start-up critical path.
- Date: 2026-12-16; Status: resolved by design.

### G-035 Linux monotonic time stops during suspend
- Symptom: after a laptop resumes, timers and liveness deadlines act as if no time passed.
- Cause: `Instant` uses `CLOCK_MONOTONIC`, which does not advance while the system is suspended.
- Fix: detect wake by comparing monotonic and wall-clock progress between heartbeat ticks; use `MissedTickBehavior::Delay`.
- Date: 2026-12-16; Status: resolved by design.

### G-036 Dropping a tokio Runtime waits for blocking tasks
- Symptom: the process stays alive after the window closed.
- Cause: `Runtime` drop waits for running `spawn_blocking` tasks (a stuck keychain or device call).
- Fix: take the runtime out of the GPUI global and call `shutdown_timeout`; a watchdog ends the process after 5 s.
- Date: 2026-12-16; Status: resolved by design.

## Protocol

### G-037 The server disconnects a client that stops reading
- Symptom: the connection drops during a long replay or a slow UI turn.
- Cause: the OwnCord server buffers 256 frames per client and has a 10 s write timeout; tokio-tungstenite answers protocol pings only while the read half is polled.
- Fix: a reader task that always reads and never waits on the reducer; a full reducer queue ends the attempt deliberately and resumes from the applied watermark.
- Date: 2026-12-16; Status: resolved by design.

### G-038 Channel events reach only focused subscribers
- Symptom: messages in a channel opened earlier stop updating after the user moved on, or after a reconnect.
- Cause: the server publishes `chat_message`, edits, deletes and reactions to the focused channel's topic and the `thread_focus` slot only; other channels get `channel_activity`. The thread slot is not carried across a reconnect.
- Fix: re-send `channel_focus` and `thread_focus` after every `auth_ok`; mark unsubscribed windows stale and revalidate them on refocus.
- Date: 2026-12-16; Status: resolved by design.

### G-039 One call per account across devices
- Symptom: joining voice on another device ends the call here; `ready` still lists the user in voice.
- Cause: a `voice_join` from a second device moves the call; the old device gets `voice_disconnected` ("Call moved to another device"), while rosters keep listing the user.
- Fix: track call ownership; show "in a call on another device", never auto-rejoin, and send `voice_leave` only for a call held here.
- Date: 2026-12-16; Status: resolved by design.

## CI and tooling

### G-040 Software Vulkan on CI makes GPU timings meaningless
- Symptom: frame-time numbers on CI vary widely and are far from real hardware.
- Cause: Linux runners render with lavapipe (software Vulkan).
- Fix: CI gates only CPU-side counters and deterministic metrics; absolute timings run on reference machines per release.
- Date: 2026-12-16; Status: accepted.

### G-041 Packaging tools' release cadence
- Symptom: `cargo-packager` and its updater crate had no release for over a year at the time of the review.
- Cause: slow upstream maintenance.
- Fix: use cargo-packager only for producing installers (our own updater), re-check its health before the release phase; fallback is a hand-written `makensis` script.
- Date: 2026-12-16; Status: open (re-check in phase 5).

### G-042 Some documentation hosts are unreachable from sandboxed agent sessions
- Symptom: docs.rs, gpui.rs and GitHub web pages fail to load during research.
- Cause: network allowlists of the session.
- Fix: read crate source tarballs from `static.crates.io` and the crates.io JSON API; mark anything unverified as such.
- Date: 2026-12-16; Status: workaround.

### G-043 gpui 0.3.0 does not build on older stable Rust
- Symptom: `error[E0658]: use of unstable library feature drop_guard` in `gpui-0.3.0/src/app.rs`.
- Cause: gpui tracks the latest stable Rust and uses `std::mem::DropGuard`, which older stable toolchains still gate (rustc 1.97.0 failed; 1.100.1 built).
- Fix: build with a current stable toolchain (CI uses `dtolnay/rust-toolchain` stable); pin the toolchain in a `rust-toolchain.toml` when the workspace lands.
- Date: 2026-12-16; Status: resolved.
- Refs: gpui 0.3.0 README ("tracks the latest stable release").

### G-044 gpui-kit exposes preedit only through the platform input-handler trait
- Symptom: no public accessor for the marked (preedit) text of a gpui-kit input; `ime_marked_range` is private.
- Cause: `InputState` / `TextareaState` keep the marked range internally and publish only `is_composing()` and the `EntityInputHandler` implementation.
- Fix: call `marked_text_range`, `text_for_range` and `selected_text_range` from `gpui::EntityInputHandler` (UTF-16 ranges) inside `entity.update`; refresh from `cx.observe_in` on the input entity.
- Date: 2026-12-16; Status: workaround.
- Refs: gpui-base 1.0.0 `input/base/state.rs`.

### G-045 `Window::focus` shadows the `VisualContext` helper
- Symptom: `this method takes 2 arguments but 1 argument was supplied` on `window.focus(&handle)`.
- Cause: in gpui 0.3.0 `Window::focus` takes `(&FocusHandle, &mut App)`.
- Fix: call the input state's own `focus(window, cx)` inside `entity.update`.
- Date: 2026-12-16; Status: resolved.

### G-046 The IME probe window does not open in a headless container
- Symptom: under Xvfb with no GPU the probe prints nothing and never shows a window; it does not exit.
- Cause: not confirmed; GPUI renders through wgpu and the sandbox has no GPU, so a missing Vulkan adapter is the likely reason.
- Fix: run the probe only on real desktops; CI builds it but does not launch it. IME behaviour is untested by automation (see G-040).
- Date: 2026-12-16; Status: accepted.

### G-047 cargo-deny merges build-time dependencies into the checked graph
- Symptom: `cargo deny check bans` fails with "feature 'ring' for crate 'rustls' is explicitly denied" on a graph containing `livekit =0.13.0`, although `cargo tree -e normal -i ring` is empty.
- Cause: `webrtc-sys` has a build dependency `webrtc-sys-build`, which downloads the prebuilt libwebrtc with `reqwest 0.12` and rustls with `ring`. Cargo keeps build-dependency features apart from the linked graph, but cargo-deny merges both, so the build tool's features count as ours.
- Fix: `[graph] exclude = ["webrtc-sys-build"]` in `deny.toml`. With it the rustls `ring` feature ban holds and `ring` itself can be banned. Re-check on every LiveKit bump; the link-probe workflow runs the bans against the LiveKit graph.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: probes/link, cargo-deny 0.22.3, webrtc-sys 0.4.0, webrtc-sys-build 0.3.22.

### G-048 Cargo warns about unused dependencies and unused workspace dependencies
- Symptom: `warning: unused dependency` / `unused workspace dependency` on every build of the skeleton crates.
- Cause: Cargo 1.100 lints declared dependencies that no target uses (`cargo::unused_dependencies`, `cargo::unused_workspace_dependencies`), and phase 0 declares the layer edges before any code uses them.
- Fix: each skeleton crate marks its declared edges with `use <crate> as _;` until real imports replace them; exact pins for gpui, gpui-kit and LiveKit enter `[workspace.dependencies]` with their first user (the pins are noted in the root `Cargo.toml`). Do not silence the lint workspace-wide.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-049 A workspace member glob over an empty folder is an error
- Symptom: `failed to load manifest for workspace member .../app/features/*`.
- Cause: Cargo treats a glob in `members` that matches nothing as a missing manifest.
- Fix: list feature crates by path in `members` as each lane creates one.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-050 Clippy reads only the nearest clippy.toml
- Symptom: a ban in the root `clippy.toml` stops applying to `app/` crates once `app/clippy.toml` exists.
- Cause: clippy searches upward from the package directory and stops at the first `clippy.toml`; files are not merged.
- Fix: `app/clippy.toml` repeats every root setting plus the `std::fs` bans; `cargo xtask check-clippy-config` fails when it is not a superset. How clippy treats paths it cannot resolve: G-056.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-051 webrtc-sys needs clang 21, which Ubuntu 24.04 does not package
- Symptom: a local Linux build of the link probe stops in the `webrtc-sys` build script: "clang++ is clang 18, but the hermetic libc++ shipped with this libwebrtc requires clang 21 or later".
- Cause: see G-026. Ubuntu 24.04 packages clang up to 20; clang 21 comes from apt.llvm.org. Sessions whose network allowlist excludes apt.llvm.org cannot install it. The libwebrtc archive itself (tag `webrtc-a6e4448` for webrtc-sys 0.4.0, about 720 MB extracted) does download through such sessions.
- Fix: build and link LiveKit-dependent code in CI (link-probe workflow) or on a machine with clang 21; `cargo tree` and `cargo deny` work without it.
- Date: 2026-12-16; Status: workaround.
- Refs: webrtc-sys 0.4.0, webrtc-sys-build 0.3.22.

### G-052 gitleaks reports the pinned apt.llvm.org key fingerprint
- Symptom: the secret scan reports `generic-api-key` in `.github/workflows/link-probe.yml`.
- Cause: a 40-character hex value assigned to a variable whose name contains `KEY` matches the generic rule; it is the public signing-key fingerprint.
- Fix: an inline `# gitleaks:allow` with the reason on that line only; never a path-wide allowlist.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-053 syn 3 renamed the fn safety field
- Symptom: `no field 'unsafety' on type Signature` after moving xtask to syn 3.
- Cause: syn 3 replaced `Signature::unsafety: Option<Token![unsafe]>` with `safety: Safety` (`Safe`, `Unsafe`, `Default`). serde_derive, thiserror and tracing-attributes already use syn 3, so staying on syn 2 adds a duplicate.
- Fix: match `syn::Safety::Unsafe(_)`; other items (`ItemImpl`, `ItemTrait`) still use `unsafety`.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: syn 3.0.10.

### G-054 cargo-deny has no `--config` option on `check`
- Symptom: `cargo deny check --config deny.toml` fails with "unexpected argument '--config'".
- Cause: cargo-deny 0.22 finds `deny.toml` by walking up from the manifest directory.
- Fix: run `cargo deny --manifest-path probes/link/Cargo.toml check` (or from the probe folder); the repository `deny.toml` applies.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: cargo-deny 0.22.3.

### G-055 gpui 0.3 does not build on older stable toolchains
- Symptom: `use of unstable library feature 'trim_prefix_suffix'` in `gpui-macros 0.3.0` (`derive_inspector_reflection.rs`).
- Cause: gpui's macros use `str::trim_prefix`, which is not stable in Rust 1.97.0; gpui declares no `rust-version`, so Cargo does not say which toolchain it needs.
- Fix: build with the pinned toolchain in `rust-toolchain.toml` (1.100.1 builds it). Same root cause as G-043. A folder outside the repository does not see that file, so scratch builds need `cargo +1.100.1`.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: gpui-macros 0.3.0, rust-toolchain.toml.

### G-056 Clippy disallowed paths: a missing crate is silent, a missing item warns
- Symptom: none at first; the earlier config set `allow-invalid = true` on every entry for crates that are not yet dependencies, which would also have hidden a renamed or misspelt item.
- Cause: clippy 1.100 skips a `disallowed-methods` path whose crate is not in the package's dependency graph, without a warning, and warns "does not refer to a reachable function" when the crate is present but the item is not. `allow-invalid = true` silences only the second case.
- Fix: no `allow-invalid` entries; a ban on a crate that is not yet a dependency is inert until it is, and an upstream rename or a typo here shows up as a warning (an error under `-D warnings`). Checked by removing the flag (no warnings) and misspelling a `std` path (warning).
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: clippy.toml, app/clippy.toml, clippy 1.100.1.
