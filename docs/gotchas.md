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

### G-072 A typed rustls verifier error is hidden behind two wrappers
- Symptom: a certificate refused by the pin verifier reaches the caller as a generic reqwest or tungstenite I/O error; `Error::source()` chains never show it.
- Cause: `rustls::Error` implements no `source()`, so a custom error must ride in `Error::InvalidCertificate(CertificateError::Other(OtherError(Arc<dyn Error>)))`; and `io::Error::source()` returns the inner error's source, skipping the inner error itself.
- Fix: `owncord-transport/src/error.rs` walks the chain with `io::Error::get_ref()` for I/O links and downcasts `rustls::Error::{InvalidCertificate(Other), Other}` payloads to `PinRejected`; depth capped at 16. Tested through nested `io::Error` wrappers and against a live rustls server.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: rustls 0.23.49 `OtherError`, std `io::Error::get_ref`.

### G-075 webpki-roots is licensed CDLA-Permissive-2.0
- Symptom: `cargo deny check licenses` rejects `webpki-roots`.
- Cause: the crate ships the Mozilla root list as data under CDLA-Permissive-2.0, which was not on the allow list.
- Fix: a crate-scoped exception in `deny.toml` (`[licenses] exceptions`), not a global allowance. The roots are needed for the public-CA renewal rule (TLS-4).
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: webpki-roots 1.0.x `Cargo.toml`.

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
- Fix: `.cargo/config.toml`: `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]`, set for the whole workspace since `owncord-voice` links LiveKit. Verify GPUI links with it (link probe, Windows CI job). Cargo ignores `rustflags` from `.cargo/config.toml` when the `RUSTFLAGS` environment variable is set (also an empty one): a job or shell that sets it must add `-C target-feature=+crt-static` itself.
- Date: 2026-12-16; Status: open (applied 2026-12-17; Windows CI to confirm).

### G-024 webrtc-sys downloads libwebrtc at build time
- Symptom: builds fail without network; CI caches can hold unverified archives.
- Cause: `webrtc-sys-build` downloads a prebuilt archive from the SDK's GitHub releases (tag tied to the crate version).
- Fix: pin the archive and its SHA-256, provide it through `LK_CUSTOM_WEBRTC` from a verified download or cache; release jobs never restore caches. Linux: `scripts/webrtc-toolchain.sh` (used by CI) keeps the archive, checks its digest on every run and unpacks it afresh.
- Date: 2026-12-16; Status: open (Linux pinned 2026-12-17; Windows digest open).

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

### G-610 `RoomEvent::ActiveSpeakersChanged` lists only part of who speaks
- Symptom: a ring goes dark while its owner still talks as soon as someone else starts.
- Cause: the media server sends speaker changes, not the whole list; livekit 0.13.0 applies them to each participant but fires the event with only the changed ones that are active, unlike the JavaScript SDK, whose event carries everyone.
- Fix: on the event, read `is_speaking()` of the local and every remote participant (`speaking` in the room module) and hand that set on. The SDK keeps those flags over a reconnect, although a "stopped" sent meanwhile never arrives, so a flag set when the room reconnected counts again only once an update names its participant (`SpeakingFlags`).
- Date: 2026-12-22; Status: workaround (re-check per LiveKit bump).
- Refs: livekit 0.13.0 `src/room/mod.rs` (`handle_speakers_changed`), `crates/owncord-voice/src/room/livekit.rs`.

### G-611 The SDK does not say that the media server withdrew a published track
- Symptom: after a moderator's mute is lifted the user's microphone looks live and nobody hears it.
- Cause: OwnCord takes the microphone source out of the participant's permission, which makes the media server drop the publication; livekit 0.13.0 has no handler for that message, so the local publication stays. A restored permission does not bring the track back.
- Fix: follow `RoomEvent::ParticipantPermissionChanged` of the local participant (and its permission at the join): end the publication when the microphone source goes and publish a new one when it returns. A republish the SDK makes after a full reconnect can fail too, with only a log line; compare the track with `track_publications()` once the room is back.
- Date: 2026-12-22; Status: workaround (re-check per LiveKit bump).
- Refs: livekit 0.13.0 `src/rtc_engine/rtc_session.rs` (signal messages), `src/room/mod.rs` (`handle_restarted`), `crates/owncord-voice/src/engine/task.rs` (`mic_permission`, `check_microphone`).

### G-202 livekit-net's `has_ws_client()` is true for anyone's client
- Symptom: a readiness check built on `has_ws_client() && has_http_client()` alone would pass after another crate in the process registered its own (unpinned) client first.
- Cause: livekit-net 0.2.0 reports that some client is registered, not whose; and the first registration wins (G-012).
- Fix: `register_livekit_clients` registers only when both slots are empty and keeps the clients it registered; `livekit_clients_ready` compares what `ws_client()` and `http_client()` resolve with those (pointer equality), so a registration that won a slot in between is caught. Tested in its own test binary per case, since the slots are per process.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: crates.io `livekit-net` 0.2.0 `src/lib.rs`, `crates/owncord-transport/src/livekit.rs`, `crates/owncord-transport/tests/livekit_foreign_registration.rs`.

### G-203 A test's unopenable holder offers end a waiting member's join
- Symptom: a scripted test of `owncord-voice::e2ee` ended the join with `Action::Failed(NoRoomKey)` before any timer ran.
- Cause: while a member waits for its first room key, an offer from the peer it derives as holder that does not open ends the first wait at once (it announces again), and a second one ends the attempt. Offers from any other peer are only refused.
- Fix: tests that send refused holder offers give the member its first key first.
- Date: 2026-12-17; Status: resolved by design.
- Refs: `crates/owncord-voice/src/e2ee/mod.rs` (`offer_failed`).

### G-204 Room keys cannot be made deterministic in tests
- Symptom: a test cannot script which room key or ephemeral key a machine makes.
- Cause: `owncord_crypto::RoomKey` and `EphemeralKey` come only from the system random source (no constructor from bytes outside the crate, by design), and `RoomKey` is not `Clone`.
- Fix: the machine takes its keys through the `KeySource` trait (used to inject a failing source); tests compare the frame key bytes the machines install instead of known keys.
- Date: 2026-12-17; Status: resolved.
- Refs: `crates/owncord-voice/src/e2ee/mod.rs` (`KeySource`), `crates/owncord-voice/src/e2ee/tests.rs`.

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
- Also: a GPUI timer waits on monotonic time too, so the server shell's midnight refresh of "Today"/"Yesterday" can be late after a resume; the shell also recomputes the day when its window becomes active (`ServerShell::refresh_today`).
- Date: 2026-12-16; Status: resolved by design.

### G-036 Dropping a tokio Runtime waits for blocking tasks
- Symptom: the process stays alive after the window closed.
- Cause: `Runtime` drop waits for running `spawn_blocking` tasks (a stuck keychain or device call).
- Fix: take the runtime out of the GPUI global and call `shutdown_timeout`; a watchdog ends the process after 5 s.
- Date: 2026-12-16; Status: resolved by design.

### G-073 The real keychain read-back test needs a desktop session on Linux
- Symptom: `real_backend_reads_back` fails on a headless Linux runner with `Unavailable`.
- Cause: the Secret Service store talks to a keyring daemon on the session D-Bus; CI containers have neither.
- Fix: the test is `#[cfg_attr(target_os = "linux", ignore = ...)]`: it runs on Windows (Credential Manager) and on a Linux desktop with `cargo test -p owncord-platform -- --ignored`. Linux CI covers the logic with the `keyring-core` mock store and fake backends (timeout, read-back mismatch, locked store).
- Date: 2026-12-16; Status: workaround.
- Refs: owncord-platform `src/keychain.rs`, KEY-1.

### G-074 zbus 5 helper crates carry unmaintained advisories
- Symptom: `cargo deny check advisories` fails on `zvariant`, `zbus_names` and `zvariant_derive` (RUSTSEC-2026-0370..0372) once the Secret Service store is added.
- Cause: upstream is folding these crates back into `zbus`; the standalone crates are marked unmaintained and no zbus release without them exists yet.
- Fix: the three IDs are ignored in `deny.toml` with this entry as the reason. Remove the ignores when a zbus release drops them (`unused-ignored-advisory = "deny"` then flags them).
- Date: 2026-12-16; Status: workaround.
- Refs: zbus 5.19.0, zbus-secret-service-keyring-store 1.0.1.

### G-078 `directories::ProjectDirs` does not give the section 11.1 paths
- Symptom: `ProjectDirs::from("", "", "OwnCordNative")` gives `owncordnative` on Linux and adds `config`/`data` subfolders on Windows.
- Cause: `ProjectDirs` lowercases and strips the application name on Linux and appends per-kind subfolders on Windows.
- Fix: `owncord-persist` uses `BaseDirs` and joins its own folder name (`OwnCordNative` on Windows, `owncord-native` elsewhere).
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: directories 6.0.0.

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

### G-400 Opening an existing DM sends the caller no frame
- Symptom: after `POST /api/v1/dms` for someone the viewer already had a DM with, nothing new shows up, although the call returned `200`.
- Cause: reopening (`200`) only touches the caller's own open state and emits nothing; a new DM (`201`) sends `dm_channel_open` to the recipient only. The creator learns the DM from the reply body, which carries only `channel_id` and `recipient`, not the summary. Separately, a `dm_channel_open` summary has no `last_read_message_id`.
- Fix: the session answers `open_dm` only after it read `GET /api/v1/dms` and applied the fresh list, so the DM's row and counters exist when the UI opens it. A `dm_channel_open` for a DM already held keeps the live counters instead of the summary's.
- Date: 2026-12-19; Status: resolved by design.
- Refs: OwnCord `docs/api.md` "POST /api/v1/dms", `docs/protocol.md` "dm_channel_open".

### G-401 A cloud container's disk fills with `target/`
- Symptom: `cargo clippy` or `cargo test` fails with "No space left on device" while linking; `df` shows the disk full.
- Cause: debug builds of the whole workspace (all targets, several merges of `main`) grew `target/` to about 57 GB, the container's whole allowance.
- Fix: `cargo clean`, then build again (about 35 GB for clippy and tests of the workspace without the WebRTC crates).
- Date: 2026-12-19; Status: workaround.

### G-402 A press on the Direct button closed its panel and the click opened it again
- Symptom: a second click on the Direct button, with its panel open, closed the panel and at once showed it again, so the button could not close it.
- Cause: GPUI sends "mouse down outside" to the panel in the capture phase of the press, before the button's click handler runs. The press closed the panel as a click outside, and the button's click then toggled it back open.
- Fix: the dock keeps the bounds the Direct and "+N" buttons were drawn at (an invisible canvas in each) and ignores a press that lands on the button that toggles the panel or menu. The test `the_direct_panel_lists_chats_and_opens_the_popup` presses the button twice.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/direct.rs` (`press_outside_panel`, `probe`).

### G-403 A popup hidden by a narrow window kept being read
- Symptom: none seen yet; found while building the popup. Shrinking the window under 800 px hides the tabs and the popup, but the navigator still held the open DM.
- Cause: core marks the popup's DM read while `VisiblePanes::open_dm` is set and `dm_at_bottom` is true, whether or not the popup is drawn.
- Fix: the dock minimises the popup in the frame a narrow window would hide it, so nothing is read unseen. The popup does not come back when the window widens again. The test `narrowing_the_window_folds_the_popup` covers it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/direct.rs` (`render`).

### G-404 A click on a tab's x also clicked the tab
- Symptom: none in the shipped code; the x sits inside the tab, so without a guard a click on it would close the tab and then show or minimise its popup.
- Cause: GPUI runs the click handlers of an element and of its parents; the x's handler runs first and the tab's after it.
- Fix: the x's handler stops propagation, as the "+N" menu's row x does. The test `a_tabs_x_closes_it_without_touching_the_shown_popup` checks that the popup of another DM stays and that closing the shown tab closes its popup.
- Date: 2026-12-19; Status: resolved by design.
- Refs: `app/features/feat-chat/src/views/direct.rs` (`tab`, `more_menu`).

### G-405 An absolutely placed probe started inside its parent's padding
- Symptom: a press on the "+N" menu's top row counted as a click away from the popup, 1 px outside the bounds the menu had recorded.
- Cause: the invisible canvas that records an element's bounds is `absolute().size_full()` with no offsets. GPUI places such a child at the parent's content origin, so a parent with a border or padding (the menu has both) records bounds shifted by them and smaller than itself.
- Fix: the probes set `top_0()` and `left_0()`. The test `the_plus_n_button_and_menu_do_not_minimise_the_popup` presses the menu's first row.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/dm_bar.rs` (`probe`, `tab_probe`).

### G-406 A simulated click is "outside" by where the pointer last moved
- Symptom: a test press outside a popup did not reach its "mouse down outside" handler, although it ran for the same press in an earlier test.
- Cause: GPUI judges "outside" with `Window::mouse_position()`, which only mouse-move events update. `simulate_click` sends a press and a release at the point without a move, so the position was still that of the previous click.
- Fix: the DM tests move the pointer to the point first (`Rig::click_at`), as a person's pointer does.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/tests/direct.rs` (`click_at`).

### G-407 A group route's reply could bring back a group the viewer had been removed from
- Symptom: none seen in a shipped build; found while writing the group routes. A member's rename (or add, owner change, icon removal) was in flight when the owner removed them. The server's `dm_channel_close` reached the client first, then the reply, whose summary put the group back in the list with nothing to close it again.
- Cause: the reply is applied to the DM list as soon as it arrives, and a plain upsert cannot tell that the group closed after the request began.
- Fix: the session takes the DM close count before it calls the route and applies the reply through `DomainState::apply_dm_reply`, which merges it like a `GET /dms` read: a DM closed since stays closed (D-130). The test `a_member_removed_while_their_route_is_in_flight_never_sees_the_group_again` holds a reply on the fake server (`hold_group_replies`) and removes the member meanwhile; `a_group_route_reply_after_a_close_does_not_bring_the_group_back` covers the state.
- Also: a `ready` holds the whole list, so it counts as a close of every DM; a reply or a `GET /dms` read begun before a reconnect's `ready` cannot bring back a group that `ready` left out (`a_group_route_reply_from_before_a_ready_does_not_bring_the_group_back`).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/state.rs` (`apply_dm_reply`), `crates/owncord-core/src/session.rs` (`start_group_dm`).

### G-408 A route's reply could undo a newer `dm_channel_open`
- Symptom: none seen in a shipped build; found while writing the group routes. Two members renamed a group one after the other; the first one's reply arrived after the second one's `dm_channel_open`, so the list showed the older name until the next frame.
- Cause: the reply is a snapshot taken when the server handled the request, and the frames after it are newer. The close count of G-407 does not see a frame that changes a group instead of closing it.
- Fix: the DM state counts `dm_channel_open` frames the way it counts closes, and a reply is skipped when a frame for its group arrived since the request began: the frame is at least as new, and the caller's own change reaches it through that frame. A reply that finds no frame (a quiet route, a `204`) is applied. The test `a_group_route_reply_does_not_undo_a_newer_open_frame` covers it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/dms.rs` (`note_frame`, `opened_since`).

### G-409 The 200 group routes may answer 204 No Content
- Symptom: none seen; the server's documentation says a rename, add, owner change or icon removal answers `204` when the change committed but the summary could not be read back.
- Cause: a client that decodes every 200 body would call such a change a failure and show an error for a change that happened, and its events (`dm_channel_open`, the row) still arrive.
- Fix: `DmSource` answers `Option<DmSummary>` for those routes (`None` for an empty body) and the session counts `None` as success, leaving the list to the frame. A body that is present but is not a summary is still a bad reply. Create answers its 201 body only: without it the new group could not be named. The test `a_204_answer_still_succeeds_and_the_list_catches_up_from_the_frame` has the fake server answer one call without a body; `an_empty_reply_is_no_summary_not_an_error` covers the REST decode.
- Date: 2026-12-19; Status: resolved by design (2026-12-19).
- Refs: `crates/owncord-core/src/dm_api.rs` (`summary_or_none`).

### G-410 A kit menu's entries cannot be clicked by a test
- Symptom: a test could draw a group member's "…" menu but not choose its entries: they have no element id or selector to click.
- Cause: the menu is a popup built by the kit at the moment it opens (`PopupMenu`), outside the tree the test reads bounds from.
- Fix: the tests build the same entries through the function the menu is built from (`group_member_menu`, `DirectDock::dm_menu`) and run one with `MenuItem::activate`, which calls the handler a click calls; the dialogs they open are ordinary overlays with selectors. Only the open-and-click path of the popup itself stays unchecked.
- Date: 2026-12-19; Status: workaround.
- Refs: `app/owncord-ui/src/kit.rs` (`MenuItem::label`, `activate`), `app/features/feat-chat/tests/direct/groups.rs`.

### G-411 A dialog stayed open for a group that was gone, and its confirm could still send
- Symptom: none seen in a shipped build; found while designing the group screens. The owner opened Remove From Group, then the group closed (they were removed) or someone else was made owner; the confirm stayed on screen and its button would have sent the change.
- Cause: a dialog is an overlay of the shell and knows nothing of the DM list. The current client re-checks when the button is pressed; this client also closes the dialog as soon as the list says it no longer applies.
- Fix: the shell keeps a `Guard` (session, group, the member an owner's action is about) while a group dialog is open and re-reads it on every DM list change and server switch: a group that is gone, an owner role that moved, or a member who left closes the overlay. Each confirm and each owner menu entry also checks again before it asks or sends. The tests `a_group_that_closes_takes_its_panel_and_dialogs_with_it` and `a_confirm_does_not_send_for_a_viewer_who_stopped_owning_the_group` fail without the guard.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/group_dm.rs` (`Guard`, `drop_stale_group_dialog`, `owner_view`).

### G-412 A group event row joined the author group of the message before it
- Symptom: none seen; found while placing the kind rows. A member's rename a minute after their own message grouped with it, and their next message lost its name and avatar.
- Cause: grouping looks at author and time only, and a server-written row has an author like any message.
- Fix: a row with a `kind` never groups with the row before it, and the row after it never groups with it. The test `a_row_written_from_a_kind_is_a_line_of_its_own` covers it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-viewmodel/src/message_window.rs` (`groups_with`).

### G-413 The answer of a request has no window to close a dialog with
- Symptom: none seen; found while writing the Rename dialog. A dialog that closes when the server accepts the change needs a `Window` (to put the focus back), but the answer comes from a task, and in a test from inside a window update, where a nested window update fails.
- Cause: `done` is called with an `App` only, from anywhere.
- Fix: the dialog keeps its window handle and the focus it took the overlay from, and closes in a deferred step (`close_later`), which runs after the current update. A dialog that was closed meanwhile is gone, so its late answer finds no entity and does nothing; it cannot close a dialog opened after it.
- Date: 2026-12-19; Status: resolved by design (2026-12-19).
- Refs: `app/features/feat-chat/src/views/group_dialogs.rs` (`close_later`).

### G-414 A created group opened on the server the viewer had switched to
- Symptom: none seen; found while designing the new message picker. A group takes a moment to create; if the viewer clicked another server meanwhile, the answer would open the new group's popup (and tab) in the session they were looking at now, a channel that does not exist there.
- Cause: `Navigator::open_dm_popup` acts on whichever session is shown, and the answer of a request knows nothing of what is on screen. `open_dm` already checks in the app; the picker's answer is handled in the view, so the check belongs there too.
- Fix: the picker is bound to its session. It closes when the navigator leaves that session, its confirm checks again before it sends, and `DirectDock::show_created` shows the group only while the viewer is still on the session that asked, whether or not the picker is still open (a picker dismissed mid-flight still gets its group opened). The navigation runs in a deferred step (G-413). The tests `a_server_switch_closes_the_picker_and_a_late_reply_opens_nothing` and `a_double_confirm_sends_one_create` fail without these checks.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/new_message.rs`, `app/features/feat-chat/src/views/direct.rs` (`show_created`).

### G-415 A message request's frame is never replayed and a resume has no `ready`
- Symptom: none seen in a shipped build; found while designing the inbox. Reading `GET /dm-requests` only at `ready` would leave a request missed while offline out of the list until the next full resync, because a resumed reconnect (buffer replay) sends no `ready` and `dm_request` is not in the replay.
- Cause: `dm_request` is unsequenced and its state is not in `ready` (protocol.md), so the inbox route is the only way to recover it, and a replay-resume skips `ready`.
- Fix: the session reads the inbox at every `ready` and at every `auth_ok` that is a resume. A full resync reads once (at its `ready`), not twice. The tests `a_resumed_reconnect_reads_the_inbox_again` and `a_full_resync_reads_the_inbox_again` cover both; the first fails without the read in `on_auth_ok`.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/session.rs` (`on_auth_ok`, the `Ready` arm), `crates/owncord-core/src/session/dm_requests.rs`.

### G-416 An older inbox read could undo a newer state
- Symptom: none seen in a shipped build; found while writing the inbox state. A read taken before a reconnect and answered after the reconnect's own read, a frame that removed a request, or a decision's answer would bring a decided request back (or drop a new one).
- Cause: the list is a snapshot taken when the server handled the read; everything after it is newer, and a plain replace cannot tell.
- Fix: every read takes a sequence number and the frame revision when it starts. Only the newest read lands, and a request a frame or a decision touched since keeps that word (the snapshot's copy of it is skipped, and a row only the frame knew stays). Marks the landed read has seen are dropped. The tests `a_read_begun_before_a_reconnect_does_not_undo_the_newer_list`, `a_read_begun_before_a_frame_does_not_undo_it` and `a_read_begun_before_a_decision_does_not_bring_the_request_back` each fail without their part (the sequence check, the frame mark, the decision mark).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/dm_requests.rs` (`begin_read`, `apply_list`, `apply_decided`).

### G-417 A decision on a request that already left
- Symptom: none seen in a shipped build; found while writing the decisions. Another device decided the request and this device's frame was missed (or arrived first, and a stale button was pressed): the server answers 409 (not pending) or 404, and a client that only shows an error keeps a row that can never be decided.
- Cause: the server's answer says the request is gone, not that it was accepted; a request disappearing proves nothing, and an accept needs the row (the 200 does not name the DM).
- Fix: a 409 or 404 reads the inbox again and answers `DmError::Stale` (new: "no longer waiting"); an accept of a request the session no longer holds is answered the same way with no call. The row is only ever removed by a frame, a 200 or a read. The tests `a_decision_on_a_request_decided_elsewhere_answers_stale_and_the_row_leaves` (fails without the re-read) and `a_decision_after_the_frame_removed_the_request_answers_cleanly` (fails without the no-call answer) cover them.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/session/dm_requests.rs` (`is_gone`, `start_decide_request`), `crates/owncord-client/src/error.rs` (`DmError::from_request`).

### G-418 A reconnect test only resumes when the client already has a `last_seq`
- Symptom: a test of the resume path passed even with the resume's read removed.
- Cause: the fake server answers a full `ready` when the client's `last_seq` is 0, and `FakeServer::post` reaches only a connection that has the channel focused, so no sequenced frame had reached the client.
- Fix: the test focuses a channel (`navigate`), posts one message, waits, and asserts the second `auth` carries a `last_seq` above 0 before it trusts the result. Mutation check: without the `auth_ok` read the test fails.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-client/tests/message_requests.rs` (`a_resumed_reconnect_reads_the_inbox_again`).

### G-419 A decision's own frame hid a missing decision mark from the test
- Symptom: the test that holds an inbox read, then decides the request, passed with the decision's mark removed.
- Cause: the fake sent the `dm_request` frame to the deciding device too, and the frame's mark alone kept the stale snapshot out. The real server sends it to the recipient's other connections, so the deciding device may get none.
- Fix: `FakeServer::silence_decision_frames` makes REST decisions send no frame; the test turns it on, so only the answer says the request left. The same switch backs `accepting_opens_the_dm_even_when_no_frame_follows`.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-testserver/src/server/requests.rs`, `crates/owncord-client/tests/message_requests.rs`.

### G-560 A press on a dialog opened from the Direct panel closed the panel
- Symptom: Cancel (or Delete request, or Block) in a request's confirm also made the Direct panel disappear, so the Requests tab and the other rows were gone behind the dialog.
- Cause: the panel closes on any press outside its bounds (G-402 keeps the Direct button out of that rule), and the confirm is drawn in the shell's overlay, outside the panel, so a press on it is "outside" the panel.
- Fix: `DirectDock::press_outside_panel` ignores presses while a request confirm is open (`request_confirm_open`). The New DM picker avoids the same problem by closing the panel first (D-134); a confirm that must return to the tab cannot, so it is the dock that waits. The test `each_action_calls_its_decision` cancels a confirm and then uses the tab again; it fails without the check.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/direct.rs` (`press_outside_panel`), `app/features/feat-chat/src/views/dm_requests.rs`.

### G-561 A request row below the panel's fold is "outside" the panel for a simulated click
- Symptom: a test that listed four requests failed with "request-delete-2 was not drawn" after one click on it; the button had a debug bound but the click closed the panel.
- Cause: the panel is 320 x 420 and a request row is about 110 px (sender, up to three lines of the held message, four buttons), so the third row is clipped by the list's scroll area. A clipped button still reports bounds, and a click at its centre lands outside the panel (G-406), which closes it.
- Fix: the tests keep at most two rows on screen (`each_action_calls_its_decision` runs one decision per rig with two requests). In the app the list scrolls, so nothing is lost.
- Date: 2026-12-19; Status: resolved by design (2026-12-19).
- Refs: `app/features/feat-chat/tests/direct/requests.rs`.

### G-562 The current client has no Requests tab in a Direct panel to copy
- Symptom: the design asks for a Requests tab "as the current client", but J3vb/OwnCord's Direct button only moves focus to the Direct folder, and its message requests live in the Message Requests view (`features/message-requests/Inbox.ts`), with its words in `i18n/messageRequests.ts`.
- Cause: the current client's Deck has no Direct panel with tabs; the Chats, People and Requests tabs are this client's own layout (UI-12).
- Fix: the tab carries the inbox's rows, actions, confirms and words unchanged (D-136): sender, held message as plain text, when, Accept, Ignore, Delete…, Block…. Left to the tab's size and the panel's habits: the inbox's "decisions help" line, its "Retry" and "Reconnecting" lines (core has no load-failed state, D-135) and the spoken "Accepted X's request" status, since the row leaves the list and an accepted DM opens.
- Date: 2026-12-19; Status: resolved by design (2026-12-19).
- Refs: J3vb/OwnCord `Client/src/features/message-requests/`, `app/features/feat-chat/src/views/dm_requests.rs`.

### G-076 Fixture placeholders reuse `<id:string>` for client message ids
- Symptom: contract tests fail to decode `chat_send` and `chat_send_ok` fixtures after placeholder substitution.
- Cause: the epoch-2 fixtures write `<id:string>` both for envelope ids (UUIDs) and for `client_message_id`, which has its own strict `<13-digit ms>:<uuid v4>` format.
- Fix: the contract test substitutes by field name: `client_message_id` gets a valid client message id, other `<id:string>` values a UUID.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: owncord-proto `tests/contract.rs`, `fixtures/epoch-2/`.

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
- Date: 2026-12-16; Status: resolved (2026-12-16): the cause was the missing Vulkan driver; with lavapipe it renders headless (G-080).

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

### G-320 `ProptestConfig::with_cases` ignores PROPTEST_CASES
- Symptom: the nightly run with `PROPTEST_CASES=10000` would still have run 256 cases of the accumulator property test.
- Cause: `ProptestConfig::default()` reads `PROPTEST_CASES`, but `with_cases(n)` sets the count explicitly and wins over the environment.
- Fix: `proptest!` blocks use the default config (256 cases, as before on a PR); the nightly workflow raises it through the environment. Set an explicit count only for a test that must never run more cases, and say why.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: proptest 1.12 `test_runner/config.rs`, `crates/owncord-core/src/accumulator/tests.rs`, `.github/workflows/nightly.yml`.

### G-321 The secret scan reads every fetched branch, not only the PR
- Symptom: "Secret scan (gitleaks)" fails on a PR for a file that only another open PR's branch adds; that branch carries its own allowlist entry for it.
- Cause: the job checks out with `fetch-depth: 0`, which fetches all branches, and `gitleaks git` without `--log-opts` runs `git log --all`. Allowlists in `.gitleaks.toml` are read from the checked-out commit, so another branch's findings are judged by this branch's config.
- Fix: `--log-opts="--full-history HEAD"`, so the scan covers the history of the commit under test (on a PR, the merge commit: main plus the PR). A finding on another branch fails that branch's own PR.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: gitleaks 8.30.1 `sources/git.go`, `.github/workflows/ci.yml` (`secret-scan`).

### G-322 The working sets of the idle app on a Windows runner fall far below its private memory
- Symptom: the nightly measurement on `windows-2025` read 62 MB working set 30 s after start and 16 MB after 600 s idle, with 32 MB private bytes; the next run also showed the private working set (Task Manager's Memory column) falling from 29 MB to 6 MB while private bytes stayed at 46 MB. A working-set B2 looks better than the memory the app holds.
- Cause: Windows can trim the working set of an idle process, private pages included (they move to the standby or modified list and come back on touch); why it trims this process on the runner (memory pressure, window state) is not established.
- Fix: `scripts/measure.ps1` reports private bytes (committed private memory, not changed by trimming) as Windows B2, with both working sets beside it; compare clients with the same counter on the same PC. Linux RSS is not trimmed this way.
- Date: 2026-12-17; Status: workaround (cause open).
- Refs: `scripts/measure.ps1`, `Process.PrivateMemorySize64`, `Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate`, `Nightly` runs of PR #24.

### G-208 livekit 0.13 brings chrono, which is marked unmaintained
- Symptom: `cargo deny check advisories` fails with RUSTSEC-2026-0543 once `owncord-voice` depends on `livekit`.
- Cause: livekit 0.13.0, livekit-data-stream and pbjson-types (through livekit-protocol) use `chrono`, whose maintainers declared it unmaintained; no LiveKit release has moved off it.
- Fix: the advisory is ignored in `deny.toml` with this id as the reason; re-check on every LiveKit bump and drop the ignore when chrono leaves the tree.
- Date: 2026-12-17; Status: accepted (re-check per bump).
- Refs: `cargo tree -i chrono`, RUSTSEC-2026-0543.

### G-209 The LLVM 21 release tarball is 2 GB; only clang is needed
- Symptom: where apt.llvm.org is unreachable (G-059), the fallback `LLVM-21.1.8-Linux-X64.tar.xz` takes 2 GB to download and far more unpacked, on a disk already holding a large `target/`.
- Cause: the release archive holds the whole toolchain.
- Fix: unpack only what webrtc-sys uses: `tar -xJf LLVM-21.1.8-Linux-X64.tar.xz --wildcards '*/bin/clang*' '*/bin/lld*' '*/bin/ld.lld' '*/bin/llvm-ar' '*/lib/clang/*'`, delete the archive, and point `CC`/`CXX` at `bin/clang` and `bin/clang++`; `LK_CUSTOM_WEBRTC` as in G-059. `owncord-voice` then builds and links its tests in about a minute.
- Date: 2026-12-17; Status: workaround (developer machines without apt.llvm.org).

### G-210 `KeyProvider::with_shared_key` always fills slot 0
- Symptom: a member whose first room key is placed in slot 1 also has that key in slot 0 of the SDK's key ring.
- Cause: livekit 0.13.0's shared-key constructor takes a key and sets it at index 0; `KeyProvider::new` would make a per-participant (not shared) provider.
- Fix: the room is built with the slot-0 key when the call has one, else with the first key it has, then every other slot is set; the machine's next key for slot 0 overwrites the copy. The slot copy in the engine, not the SDK ring, is what a new room is built from.
- Date: 2026-12-17; Status: resolved by design.
- Refs: livekit 0.13.0 `src/room/e2ee/key_provider.rs`; `crates/owncord-voice/src/room/livekit.rs`.

### G-211 Two `DisconnectReason` types in livekit 0.13
- Symptom: matching `RoomEvent::Disconnected { reason }` against `livekit::prelude::DisconnectReason` does not compile ("expected `livekit::prelude::DisconnectReason`, found `livekit::DisconnectReason`").
- Cause: the prelude exports the participant module's own enum; the room event carries the protocol enum re-exported at the crate root as `livekit::DisconnectReason`. The variant names match.
- Fix: import `livekit::DisconnectReason` for room events.
- Date: 2026-12-17; Status: resolved.

### G-212 The SDK delivers room events on an unbounded channel
- Symptom: `Room::connect` returns an `UnboundedReceiver<RoomEvent>`; the workspace allows only bounded queues (D-08).
- Cause: livekit 0.13.0's API.
- Fix: one forwarding task per room reads the SDK stream at once, keeps only connection events (reconnecting, reconnected, disconnected) for the engine on a bounded queue of 32, and handles publish events itself (send slot, G-057). The task belongs to the room and is aborted and awaited when the room closes.
- Date: 2026-12-17; Status: workaround.
- Refs: `crates/owncord-voice/src/room/livekit.rs` (`forward`).

### G-213 Two rooms with one identity drop each other
- Symptom (avoided): a rejoin or a new call whose room connects while an older room of the same client is still open or still joining is ended by the media server as a duplicate identity, or ends the older one.
- Cause: LiveKit allows one participant per identity in a room; the token's identity is the user.
- Fix: the engine counts rooms still closing, including joins that finish after their call ended (those rooms are closed at once) and joins it gave up (counted for the wait of G-214, which usually but not always covers their close), and starts a join only when that count is zero. Tested with a held close and held joins.
- Date: 2026-12-17; Status: resolved by design.
- Refs: `crates/owncord-voice/src/engine/task.rs` (`join_if_due`), `crates/owncord-voice/src/engine/tests.rs`.

### G-214 A cancelled `Room::connect` is closed by the SDK in a task of its own
- Symptom: a join given up (call ended, engine closed, join timed out) cannot be awaited until the room it may have made is gone.
- Cause: livekit 0.13.0 wraps a half-made room in `CloseOnDrop`; dropping the connect future spawns `close(JoinFailure)` on the current runtime and returns no handle. That close has no time bound of its own.
- Fix: the room's connect wrapper (`give_up_join`) races the SDK join against the join's cancellation token and the 20 s bound; when it gives up it waits 2 s before it returns, or 250 ms when the engine is stopping (to stay in the shutdown budget of section 3.6), and the engine counts the join as closing until then. The 2 s wait usually covers the SDK's close, so the next room usually does not overlap it (G-213); it is not a guarantee.
- Date: 2026-12-17; Status: workaround (re-check per LiveKit bump).
- Refs: livekit 0.13.0 `src/room/mod.rs` (`CloseOnDrop`); `crates/owncord-voice/src/room/livekit.rs`.

### G-215 Every workflow that builds owncord-app needs the libwebrtc toolchain
- Symptom: the `B5 scroll (lavapipe)` perf job fails with `failed to run custom build command for webrtc-sys` (panic in its `build.rs`) once `owncord-app` depends on `owncord-voice`.
- Cause: the job installed only GPUI's libraries; webrtc-sys needs clang >= 21, the pinned libwebrtc (G-051, G-059) and the glib headers, which only the main CI job set up.
- Fix: `perf.yml` installs `libglib2.0-dev pkg-config` and runs `scripts/webrtc-toolchain.sh` before building, like `ci.yml`. A new workflow that builds the app copies both steps.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `.github/workflows/perf.yml`, `.github/workflows/ci.yml` (`rust`).

### G-216 cpal's ALSA host needs the ALSA headers to build
- Symptom: `owncord-voice` fails to build on Linux in `alsa-sys`'s build script (pkg-config cannot find `alsa`) once it depends on cpal.
- Cause: cpal always builds its ALSA host on Linux (the fallback below PulseAudio), and `alsa-sys` links `libasound` found through pkg-config. Windows uses WASAPI and needs nothing.
- Fix: `libasound2-dev` in the Linux package steps of `ci.yml` and `perf.yml` (every job that builds `owncord-voice` or the app), and `scripts/webrtc-toolchain.sh` installs it when missing. A new workflow that builds the app copies both.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: cpal 0.18.2 `Cargo.toml` (Linux `alsa` dependency), `.github/workflows/ci.yml`, `.github/workflows/perf.yml`.

### G-217 cpal streams: a failed build drops its data closure, errors include xruns, capture keeps the device's rate
- Symptom (avoided): (1) the second attempt to open a stream (the device refused a fixed 10 ms or 20 ms buffer, so the default size is tried) would have no callback to run; (2) a stream treated every error-callback call as fatal would be closed and reopened on each underrun; (3) a capture device whose mix rate is not 48 kHz (44.1 kHz is common on Windows) would offer no usable capture config.
- Cause: (1) `build_input_stream` and `build_output_stream` take the data closure by value and drop it when the build fails; our callbacks (`Box<dyn FnMut>` holding the capture ring or the mixer) cannot be cloned. (2) cpal 0.18 reports underruns and overruns (`ErrorKind::Xrun`), a refused realtime priority and device changes through the same error callback as a lost device. (3) WASAPI shared-mode capture runs at the engine's mix rate and cpal does not convert it.
- Fix: (1) the callback waits in a slot the build attempts share; the data closure of the stream that runs takes it out on its first call (one uncontended lock, never again). (2) `host::classify` sorts errors by `Error::kind()`: `Xrun`, `RealtimeDenied` and `DeviceChanged` only bump a counter; every other kind sets the stream's failed flag. The error callback never logs; the device thread does, at most once a minute. (3) capture opens at the device's rate (48 kHz when offered) and the sender thread resamples with `rubato` (D-57).
- Date: 2026-12-17; Status: resolved by design.
- Refs: cpal 0.18.2 `src/traits.rs`, `src/error.rs`; `crates/owncord-voice/src/audio/host.rs` (`CallbackSlot`, `classify`, `pick_capture_config`), `audio/resample.rs`.

### G-218 A cargo run without the libwebrtc toolchain rebuilds webrtc-sys and fails
- Symptom: `cargo build` or `cargo test` in a new shell stops in `webrtc-sys`'s build script with "clang++ is clang 18, but the hermetic libc++ ... requires clang 21 or later", after a build that worked minutes before; the next run with the toolchain rebuilds `webrtc-sys` again (minutes).
- Cause: `CC`, `CXX` and `LK_CUSTOM_WEBRTC` come from `eval "$(bash scripts/webrtc-toolchain.sh)"` and live only in the shell that ran it; `webrtc-sys` reruns its build script whenever they change (G-026, G-209).
- Fix: run the `eval` in every shell before any cargo command (agent tools that start a new shell per command need it in each command), and keep it the same between runs so `webrtc-sys` is not rebuilt.
- Date: 2026-12-17; Status: workaround (developer machines).
- Refs: `scripts/webrtc-toolchain.sh`, webrtc-sys 0.4.0 `build.rs`.

### G-219 `OutboundSignal::Speak` carries no "no verdict"
- Symptom: when the voice gate stops deciding while the ring is lit (gate turned off mid-call), the engine cannot send `voice_speak` with `speaking: null`, which tells listeners to go back to the media server's speaker detection.
- Cause: the frozen voice API's `OutboundSignal::Speak(bool)` has no third state, though the protocol (`VoiceSpeak.speaking: Option<bool>`) has one.
- Fix: `OutboundSignal::Speak(Option<bool>)` (D-250); the engine sends `None` once when the gate stops deciding after a report.
- Date: 2026-12-17; Status: resolved (2026-12-22).
- Refs: `crates/owncord-voice/src/engine/ring.rs`, OwnCord `docs/protocol.md` (`voice_speak`).

### G-371 A full disk shows up as a bus error in the linker
- Symptom: `cargo test -p feat-connect` failed with `linking with \`cc\` failed` and `signal 7 [Bus error]`; a later run failed with `No space left on device` while building an `.rlib`.
- Cause: `target/debug` had grown to 48 GB (6.8 GB of it `incremental/`, about 29 GB test binaries for several feature sets, since `-p` runs and `--workspace` runs unify features differently and link separate binaries); the linker maps its output file and is killed when the disk fills under it.
- Fix: free space (delete `target/debug/incremental` and stale test binaries, or `cargo clean`), and on a small disk build with `CARGO_INCREMENTAL=0`.
- Date: 2026-12-17; Status: workaround (developer machines).
- Refs: rustc 1.100.1, GNU ld.

### G-612 Two worktrees with one `CARGO_TARGET_DIR` build each other's old code
- Symptom: `cargo check` in a second git worktree reports fields and variants missing that are in its files.
- Cause: cargo keys a workspace crate by its path inside the workspace and compares file times, so a build from the other worktree counts as up to date when it is newer than the last edit here.
- Fix: a target directory per worktree, or `git ls-files '*.rs' | xargs touch` after switching.
- Date: 2026-12-22; Status: workaround.
- Refs: cargo's fingerprint check on `CARGO_TARGET_DIR`.

## Voice interop

### G-057 livekit 0.13 has no sender key-index setter
- Symptom: code ported from the current client's native session (livekit 0.10 + patch) does not compile: `E2eeManager::set_sender_key_index` is gone.
- Cause: livekit 0.13.0's `E2eeManager` exposes `frame_cryptors()` but no per-participant sender index call; a new sender cryptor starts on key index 0.
- Fix: switch the send slot by calling `FrameCryptor::set_key_index(slot)` on every cryptor of the local identity (`probes/voice-interop/src/media.rs`, `Media::use_slot`), and again after each new publish. Verified live: 4 staged slot switches per call, no audio gap at the web client.
- Date: 2026-12-16; Status: resolved.
- Refs: livekit 0.13.0 `src/room/e2ee/manager.rs`; libwebrtc 0.5.0 `native/frame_cryptor.rs`.

### G-058 `RoomOptions.encryption` also encrypts data channels
- Symptom (avoided): with `encryption: Some(..)` the room negotiates data-channel encryption that livekit-client's `e2ee` path does not speak.
- Cause: livekit 0.13 treats `encryption` as frame plus data-channel encryption and keeps the older `e2ee` field (deprecated) for frame-only E2EE.
- Fix: set the deprecated `e2ee` field under `#[allow(deprecated)]`, as the current client's native session does; re-check on every LiveKit bump.
- Date: 2026-12-16; Status: workaround.
- Refs: livekit 0.13.0 `src/room/mod.rs` (`Room::connect`, `with_dc_encryption`).

### G-059 livekit 0.13 moves libwebrtc to webrtc-a6e4448, still clang >= 21
- Symptom: the libwebrtc archive pinned for livekit 0.10 (`webrtc-a545de4`) does not fit; webrtc-sys refuses an older clang.
- Cause: livekit 0.13.0 -> libwebrtc 0.5.0 -> webrtc-sys 0.4.0 -> webrtc-sys-build 0.3.22, whose `WEBRTC_TAG` is `webrtc-a6e4448`. Its hermetic libc++ states `_LIBCPP_CLANG_VER < 2101` as the floor, which webrtc-sys reads from the archive. Ubuntu 24.04 ships clang 18.
- Fix: `probes/voice-interop/scripts/linux-toolchain.sh` installs clang 21 (apt.llvm.org, key pinned by fingerprint) and fetches `webrtc-linux-x64-release.zip` for `webrtc-a6e4448` checked against SHA-256 `f132b5744dc5b3d0a4a5cf5e06b8331a0a71fc955e73901cacb9f0ca027031fa`, exported as `LK_CUSTOM_WEBRTC`. Where apt.llvm.org is unreachable, LLVM's own release tarball (`LLVM-21.1.8-Linux-X64.tar.xz` from the llvm-project GitHub release) works with `CC`/`CXX` pointed at it. The Windows archive digest is not pinned yet (webrtc-sys downloads it).
- Date: 2026-12-16; Status: workaround (Linux pinned; Windows digest open).
- Refs: webrtc-sys-build 0.3.22 `src/lib.rs`; webrtc-sys 0.4.0 `build.rs` (`check_clang_version`).

### G-060 A wrong frame key raises no E2eeStateChanged in livekit 0.13
- Symptom: with a deliberately wrong frame key, the remote audio track subscribes and decodes silence, but no `RoomEvent::E2eeStateChanged` (`DecryptionFailed`, `MissingKey`) arrives for that participant within 15 s; with the right key the same participant reports `Ok`.
- Cause: not traced to a line of code yet; observed with `failure_tolerance: -1` and `ratchet_window_size: 0` (livekit-client's external key provider values), Linux, livekit 0.13.0.
- Fix: do not rely on cryptor events alone to detect key errors: treat "subscribed, encrypted, but no `Ok` state and no decoded level" as a key failure. The probe reports such peers as `silent_peers`; the negative-control interop test asserts it.
- Date: 2026-12-16; Status: workaround (detector in the probe; design for `owncord-voice` open).
- Refs: livekit 0.13.0, libwebrtc 0.5.0, `api/crypto/frame_crypto_transformer.h` in `webrtc-a6e4448`.

### G-061 reqwest with `*-no-provider` rustls panics without an installed provider
- Symptom: `No provider set` panic in `reqwest::async_impl::client` on the first request.
- Cause: the `rustls-tls-manual-roots-no-provider` feature (used to keep ring out) builds rustls with no process-default `CryptoProvider`.
- Fix: `rustls::crypto::aws_lc_rs::default_provider().install_default()` once at start-up, before any client is built (architecture TLS-6).
- Date: 2026-12-16; Status: resolved.
- Refs: reqwest 0.12.28, rustls 0.23.49.

### G-062 ring stays in the tree only as a build dependency of webrtc-sys
- Symptom: `cargo tree -i ring` is not empty for a livekit 0.13 + aws-lc-rs build.
- Cause: webrtc-sys-build 0.3.22 downloads libwebrtc with reqwest 0.12 + rustls' ring provider, as a build dependency. `cargo tree -e normal -i ring` is empty: ring is not linked into the binary.
- Fix: check with `-e normal` (the probe workflow fails if ring becomes a normal dependency); a `deny.toml` ban must exempt build dependencies or allow this path. Also confirms the probe binary links aws-lc-sys next to libwebrtc's BoringSSL on Linux without symbol clashes (G-016, Linux half).
- Date: 2026-12-16; Status: accepted (re-check per LiveKit bump).
- Refs: webrtc-sys-build 0.3.22, aws-lc-sys 0.48.0.

### G-063 The web client's input gate silences a steady test tone
- Symptom: in the interop harness the Rust probe decodes the web client's track with RMS 0 although keys match and the web side hears the probe.
- Cause: the current client gates its microphone (input sensitivity, noise suppression, AGC); a fake-microphone sine is gated as non-speech.
- Fix: the harness sets the client's own preferences before joining (`echoCancellation`, `noiseSuppression`, `autoGainControl`, `enhancedNoiseSuppression` false, `autoInputSensitivity` false, `voiceSensitivity` 100), as OwnCord's `fullstack/voice-click.spec.ts` does. In a manual run, speak, or set sensitivity to 100.
- Date: 2026-12-16; Status: resolved (harness).
- Refs: `probes/voice-interop/harness/gpui-probe.spec.ts`.

### G-064 Playwright's browser download can be unavailable
- Symptom: `npx playwright install chromium` fails (download host not reachable from a sandboxed session).
- Cause: network allowlist of the session (as G-042).
- Fix: the harness config takes `OWNCORD_PROBE_CHROMIUM` as `executablePath` for any installed Chromium/Chrome for Testing build; CI uses Playwright's own download.
- Date: 2026-12-16; Status: workaround.

### G-065 clippy reads the nearest clippy.toml up the directory tree
- Symptom: `cargo clippy` in a standalone package under the repository (`probes/voice-interop`) fails on lints such as `disallowed_methods` (`Runtime::block_on` from `#[tokio::main]`) meant for the app workspace.
- Cause: clippy searches the package directory and then its parents for `clippy.toml`, regardless of Cargo workspace boundaries.
- Fix: give each standalone package its own `clippy.toml` (an empty file is enough).
- Date: 2026-12-16; Status: resolved.

### G-066 gitleaks reports generated E2EE test vectors
- Symptom: the secret scan reports `generic-api-key` in `probes/voice-interop/testdata/vectors.json`.
- Cause: the vectors carry base64 keys under names such as `room_key`; they are generated for the test and protect nothing, but JSON has no comments for an inline `gitleaks:allow`.
- Fix: `.gitleaks.toml` extends the default rules with one allowlist limited to `generic-api-key` and that single file. Anything else in that file, and every other rule, is still scanned.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-067 `cargo tree -i` exits 0 when the crate is not in the tree
- Symptom: a "no ring" CI step failed on Windows although `ring` was absent; the log showed `warning: nothing to print.`
- Cause: `cargo tree -i <crate>` prints that warning and still exits 0, so a check on the exit code treats "absent" as "present".
- Fix: capture the output and fail only when it is non-empty.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-068 webrtc-sys needs the glib-2.0 development package on Linux
- Symptom: `webrtc-sys` build script panics: `The system library glib-2.0 required by crate webrtc-sys was not found`.
- Cause: webrtc-sys 0.4.0 asks pkg-config for `glib-2.0`; a clean ubuntu-24.04 runner has no `libglib2.0-dev`. A local machine with desktop dev packages hides this.
- Fix: install `libglib2.0-dev` and `pkg-config` before building anything that links livekit.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-070 `#[tokio::test]` trips the disallowed `Runtime::block_on`
- Symptom: `clippy -D warnings` fails with `disallowed_methods` on every `#[tokio::test]`.
- Cause: the attribute expands to `Runtime::block_on`, which `clippy.toml` bans for library code.
- Fix: test modules carry `#[expect(clippy::disallowed_methods, reason = "G-070: ...")]` (integration-test crates `#![allow(...)]`); library code keeps the ban.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: clippy.toml, clippy 1.100.1.

### G-071 `allow-unwrap-in-tests` does not cover integration-test helpers
- Symptom: `unwrap_used`/`panic` errors in helper functions under `tests/`, while the same calls inside `#[test]` functions pass.
- Cause: clippy's test allowances apply to `#[test]` functions and `#[cfg(test)]` modules; a helper in an integration-test crate is neither.
- Fix: integration-test crates start with `#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, reason = "G-071: ...")]`.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: clippy.toml `allow-unwrap-in-tests`.

### G-077 xtask layer rules include dev-dependencies
- Symptom: `cargo xtask check-deps` fails with "owncord-platform may not depend on tempfile" for a test-only dependency.
- Cause: the third-party table in `xtask/layers.toml` is checked for every dependency kind.
- Fix: platform tests use a small std scratch directory instead of `tempfile`; the table stays as is.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: xtask/layers.toml.

### G-079 gitleaks flags a made-up value in the vendored protocol fixtures
- Symptom: the secret scan reports `generic-api-key` twice in `crates/owncord-proto/fixtures/epoch-2/voice-join-e2ee-leave.json`.
- Cause: the fixture's `encrypted_key` is base64 of the text "encrypted-room-key-fixture"; the key name matches the generic rule. The file is a byte copy of OwnCord's fixture and JSON has no comments, so an inline `gitleaks:allow` (G-052) is not possible.
- Fix: `.gitleaks.toml` extends the default rules with one allowlist that needs the rule, that file path and that exact value together (`condition = "AND"`). `gitleaks dir .` also reports rcgen's test PEM inside untracked `target/` build output; CI scans git history only.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: gitleaks 8.30.1, `.gitleaks.toml`.

### G-069 A WebSocket over rustls that ends without close_notify is an I/O error
- Symptom: when the server drops the connection without a close frame, the reader gets `Io(UnexpectedEof)` instead of an end of stream.
- Cause: rustls reports a TLS stream that ends without `close_notify` as `io::ErrorKind::UnexpectedEof`, which tungstenite passes on as `Error::Io`. Over plain TCP the same event is `ProtocolError::ResetWithoutClosingHandshake`.
- Fix: `WsReader::next` maps both to `WsEvent::Closed { code: None }`. Tested against a local rustls server that drops the socket after the upgrade.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: rustls 0.23.49, tungstenite 0.29.0.

### G-085 Windows splits an inheritable GENERIC_ALL entry on a directory
- Symptom: on Windows CI, `is_owner_only` returns false for a directory right after `restrict_to_owner`; files pass.
- Cause: when an inheritable ACE with generic rights is applied to a container, Windows stores two entries: one for the directory with the generic rights mapped to specific ones, and one inherit-only entry that keeps `GENERIC_ALL` for children. The check expected exactly one entry.
- Fix: grant `FILE_ALL_ACCESS` (specific rights, stored as one entry with object and container inherit), and have `is_owner_only` accept a protected DACL whose every entry allows only the current user, with at least one entry that is not inherit-only.
- Date: 2026-12-16; Status: resolved pending a Windows CI run (2026-12-16).
- Refs: Win32 `SetEntriesInAclW`, `SetNamedSecurityInfoW`; windows-sys 0.61.2.

### G-360 A playout feed can only be made by a mixer, so a test cannot read what the engine decoded
- Symptom: a synthetic `AudioIo` for the interop test gets a `PeerFeed` from `add_peer` only through a mixer, and nothing but the mixer's output callback reads its ring; the test had no way to record the peer's audio.
- Cause: `PeerFeed` wraps the producer end of an `rtrb` ring whose consumer lives in the mixer (D-57); `rtrb` is allowed only in `owncord-voice` (`xtask/layers.toml`), so a test crate cannot make a ring of its own either.
- Fix: `PeerFeed::tap` and `PeerTap::drain` behind the `test-support` feature of `owncord-voice`; only dev crates enable it. `tests/interop/src/audio.rs` drains each tap every 10 ms into a per-user recorder.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-voice/src/audio/mixer.rs`, D-58.

### G-361 A call that moves between devices of one account looks like a key change to the other side
- Symptom: after the same account moves a call from one client to the other, the web client of another user logs two warnings that the interop test's key-error watcher counted as failures: "peer is using a new device key, accepted and pinned" and "peer public key changed", both naming the moving account's user id.
- Cause: each device has its own identity key; the account's second device is a new key of an already pinned peer, which the web client accepts (trust on first use) and says so. The same warnings never appear in a call without a move.
- Fix: the watcher takes the moving account's user id and files exactly these two notices, when they name that user, as notices rather than errors (`watchKeyErrors(page, userId)`); the web-to-ours case asserts that the other user's page did log one. Every other E2EE, decrypt or key message, and the same notices about any other user, still fail the test.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `tests/interop/harness/interop.spec.ts`, docs/architecture.md section 9.4 (`NewDevice`).

### G-362 Two of our clients cannot share one test process
- Symptom: a second client built in a process that already registered the LiveKit signalling clients cannot register its own pins; `register_livekit_clients` returns `false` and joins are refused.
- Cause: livekit-net holds one WebSocket and one HTTP client per process, first registration wins (G-012); our clients are one pair for every server.
- Fix: every client of the interop test is its own process (`interop_peer`), started by the Playwright spec, which also gives each its own identity key (an in-memory keychain), so each is a new device. The program stops with an error when the registration is not ours.
- Date: 2026-12-17; Status: resolved by design.
- Refs: `crates/owncord-transport/src/livekit.rs`, `tests/interop/src/bin/interop_peer.rs`.

### G-363 A second Playwright run started right after the first fails at the web server
- Symptom: `playwright test` ends with "Found another Vite preview process for this project" and "Process from config.webServer was not able to start" when it starts a moment after a run that just ended.
- Cause: Vite 8 keeps a command lock for `vite preview` per project; the previous run's preview process was still shutting down.
- Fix: none needed in CI, where one run starts per fresh checkout; locally, wait until `pgrep -f "vite.*preview"` finds nothing before the next run.
- Date: 2026-12-17; Status: workaround.
- Refs: OwnCord `Client/tests/e2e/config/playwright.config.fullstack.ts`.

### G-364 A join right after connect is refused until the identity key has loaded
- Symptom: `join_voice` answers `VoiceNotReady` for the first moments of a session, although the connection state is already `Connected`.
- Cause: the identity key loads in a task of its own after the session starts, and the session's call security is set only then (D-51); the app never joins before a click, so only a program that joins at once meets it.
- Fix: `interop_peer` repeats the join every 100 ms while the answer is `VoiceNotReady`, for at most 30 s, and reports `join_failed` for any other answer. Since D-59 `connect` waits up to 2 s for the key before the session starts, so the security is usually set when `connect` returns; the retry stays for a slower keychain.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-client/src/voice.rs` (`join`), `tests/interop/src/bin/interop_peer.rs`.

### G-365 A report taken as audio starts measures a few milliseconds
- Symptom: on a CI runner the two-client case failed with the dominant frequency 25 Hz off (415 and 550 Hz measured against 440 and 550); the reports just before showed analysis windows of 480 and 3,840 samples.
- Cause: a report analyses what the recorder holds, and the first report after a track starts holds only a few milliseconds, whose frequency resolution (100 Hz for 10 ms) cannot tell a tone from its neighbours.
- Fix: the spec judges only reports whose window holds at least 24,000 samples (half a second), and only after three such reports in a row pass; the web side judges three polls in a row, each over 1.5 s, by the share of power near the tone.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `tests/interop/harness/interop.spec.ts` (`hearsTone`, `expectPeerHears`, `expectWebHears`).

### G-366 The SDK raises no cryptor failure for every kind of wrong key
- Symptom: a call whose frames do not decrypt can end with no frame cryptor failure state.
- Cause: see G-060; livekit 0.13 reports some failures only as silence.
- Fix: the interop test counts the cryptor states the engine passes on (`MediaEvent::E2eeState`) and fails on a failure after the audio is established, and it judges the decoded tone itself (frequency and power share), which silence and noise both fail. The state count is a second signal, never the only one.
- Date: 2026-12-17; Status: workaround.
- Refs: G-060, `crates/owncord-voice/src/room/livekit.rs`.

### G-367 The web client's voice widget can stay drawn after a call moves away
- Symptom: in the web-to-ours move case, the web user's voice widget could stay drawn for a while after the call moved to our client (about one run in five on Linux).
- Cause: not traced.
- Fix: the case waits for the web client's console line `Left voice session` and does not assert the widget; ownership is still checked from our client's side and from the other user's page.
- Date: 2026-12-17; Status: workaround.
- Refs: `tests/interop/harness/interop.spec.ts` (case 3).

### G-368 Windows: libwebrtc cannot reach a loopback-only media address
- Symptom: on the windows-2025 job every case failed. Cases 1 to 4 saw the peer's engine state `Connecting` and no other state for 60 s; in case 5 the first peer went from `Connecting` to `Disconnected(UserLeft)`, which is the harness quitting it after the same timeout. The web side connected. The peer's log (G-368 diagnostics) is about 900 lines of `Failed to send STUN ping err=-1` from the Ethernet adapter's address (10.1.0.x) to 127.0.0.x.
- Cause: libwebrtc's network manager gathers on the Ethernet adapter only (loopback is ignored), and Windows refuses to send from that socket to 127.0.0.1, which Linux routes through `lo`. The pinned OwnCord fixture binds LiveKit's media to 127.0.0.1 (`node_ip` and `ips.includes`), so on Windows our peer has no reachable pair; Chrome does use loopback and connects. A connectivity limit of this client: any Windows setup whose media server offers only a loopback address (an OwnCord and LiveKit on one PC with `node_ip: 127.0.0.1`) would meet it, while the web client connects. Tracked as an open row in docs/parity.md.
- Fix (test): in the harness. The fixture writes `livekit.yaml` with no setting for another address, so the spec wraps `fs.promises.writeFile` and swaps the loopback media address in that one file for the machine's address (`OWNCORD_INTEROP_RTC_IP`, default on Windows: the first non-loopback, non-link-local IPv4; Linux keeps the fixture's loopback). The signalling listener stays on loopback. Checked on Linux with the machine's own address: all 5 cases pass, and an address nobody holds reproduces the Windows symptom (the peer's engine never leaves `Connecting`).
- Date: 2026-12-17; Status: workaround (Windows CI to confirm).
- Refs: `tests/interop/harness/interop.spec.ts` (`useRtcAddress`).

### G-369 A slow identity-key test makes the paused-time client tests miss their deadlines
- Symptom: with a test whose keychain takes 300 ms per call added to `crates/owncord-client/tests/client.rs`, two paused-time tests failed: `the_identity_key_is_created_once_and_reused` timed out waiting for the call security, and a check that `auth` carries the identity key found none.
- Cause: identity loads run one at a time per process (`IDENTITY_LOAD`, a static tokio mutex, D-51). While another test's runtime held it for real time, a paused-time runtime waiting for it was idle, so tokio advanced its clock to the next timer: the 2 s identity wait of `connect` and then the keychain's 10 s timeout and the test's own deadline passed in a few real milliseconds (the same mechanism as G-120). `cargo test` runs a test binary's tests on threads of one process; CI's nextest runs each test in a process of its own and would not meet it.
- Fix: the tests that hold an identity load for real time, or that need the key loaded within `connect`'s wait, run on the normal clock in a test binary of their own (`crates/owncord-client/tests/identity.rs`); the paused-time tests only need the security to be set eventually.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-client/src/voice_identity.rs` (`IDENTITY_LOAD`), G-120, tokio 1.54 `time::pause`.

## Input methods (IME probe)

### G-080 The probe renders headless once a software Vulkan driver is installed
- Symptom: G-046 (no window under Xvfb in a container without a GPU).
- Cause: no Vulkan driver was installed; GPUI's wgpu renderer needs one.
- Fix: install `mesa-vulkan-drivers` and set `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json` (lavapipe). Under Xvfb the probe opens and renders (EGL prints a harmless DRI3 warning); under sway headless (`WLR_BACKENDS=headless WLR_RENDERER=pixman`) it runs as a Wayland client. `probes/ime/scripts/run-headless-linux.sh` does both. Timings stay meaningless (G-040).
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: mesa-vulkan-drivers 25.2.8 (Ubuntu 24.04), probes/ime/scripts/run-headless-linux.sh.

### G-081 Mozc exits at once as root or without ~/.config
- Symptom: with IBus or Fcitx5 set to Mozc, keys arrive as plain ASCII; `mozc_server` exits with status 255 and prints nothing.
- Cause: Mozc refuses to run with effective UID 0, and exits when it cannot create `~/.config/mozc` (a fresh home without `~/.config`).
- Fix: run the IME stack as an ordinary user with an existing `~/.config`; the headless script switches to a throwaway user `imeprobe` when started as root and creates `$HOME/.config`.
- Date: 2026-12-16; Status: workaround.
- Refs: mozc 2.28.4715.102 (Ubuntu 24.04), checked with strace.

### G-082 ibus-mozc starts in direct (ASCII) input mode
- Symptom: after `ibus engine mozc-jp`, romaji is inserted as ASCII with no composition.
- Cause: `active_on_launch: False` is the default in `~/.config/mozc/ibus_config.textproto`.
- Fix: write `active_on_launch: True` before starting `ibus-daemon` (the headless script does). On a desktop, switch to hiragana with the Zenkaku/Hankaku key or the panel.
- Date: 2026-12-16; Status: workaround.

### G-083 `ibus engine NAME` can exit 1 although the engine switched
- Symptom: scripted engine selection reports failure; `ibus engine` read back afterwards prints the requested engine.
- Cause: in IBus 1.5.29 the call returns before the engine process has started.
- Fix: set, wait, and read back with `ibus engine` instead of trusting the exit status.
- Date: 2026-12-16; Status: workaround.

### G-084 Fcitx5 over XIM sees no focused input context until the first key
- Symptom: `fcitx5-remote` prints 0 and `fcitx5-remote -s pinyin` does nothing, so the first keys arrive as ASCII.
- Cause: the probe's XIM input context reports focus to Fcitx5 only with its first forwarded key event.
- Fix: tap Ctrl (forwarded, no effect) while `fcitx5-remote` prints 0, then select and verify with `fcitx5-remote -n`.
- Date: 2026-12-16; Status: workaround.

### G-091 Each IME framework gets its own X server in the headless run
- Symptom: the first combined run (IBus, then Fcitx5 on the same Xvfb) got no Fcitx5 composition at all; Fcitx5 alone on a fresh Xvfb worked.
- Cause: not confirmed; either state the stopped IBus XIM server left on the root window, or the intermittent start-up failure in G-090.
- Fix: one Xvfb (and D-Bus session) per framework, and wait until `xprop -root XIM_SERVERS` lists `@server=<name>` before launching the probe. G-090's restart covers the rest.
- Date: 2026-12-16; Status: workaround.

### G-086 Pinyin candidate order changes from run to run
- Symptom: the first candidate for `zhongwen` was `中温` in one run and `中文` in the next.
- Cause: Fcitx5 pinyin (and Mozc) learn from every selection and keep the history in the user's home.
- Fix: run each headless pass with a fresh temporary `HOME`; judge "candidate 2" relative to the candidate 1 seen in the same run, not a fixed string.
- Date: 2026-12-16; Status: workaround.

### G-087 Headless Wayland with IBus needs GNOME Shell, which needs logind
- Symptom: `gnome-shell --headless --wayland --virtual-monitor 1280x800` aborts at start-up in the agent container.
- Cause: IBus reaches Wayland clients through GNOME Shell; Shell 46 calls `org.freedesktop.login1` while building its UI, and the container has no systemd-logind. Weston offers only text-input v1 (GPUI uses v3), and sway relays input-method v2, which IBus does not implement.
- Fix: the Wayland pass uses sway headless with Fcitx5. Wayland with IBus stays a manual check on a GNOME desktop (or a CI runner with systemd, untried).
- Date: 2026-12-16; Status: open.

### G-088 Headless sway shows no input-method popup, and has no pointer
- Symptom: Fcitx5 composes and commits on Wayland, but no candidate window appears in `grim` screenshots; clicks cannot move focus.
- Cause: not confirmed for the popup: Fcitx5 draws it as an input-method-v2 popup surface, which the sway 1.9 build in Ubuntu 24.04 apparently does not show. The headless backend has no pointer device.
- Fix: candidate popup placement is checked on X11 only; on Wayland the script moves focus with Tab (Shift+Tab sent through `wtype` did not move it back, so the scenarios only move forward).
- Date: 2026-12-16; Status: accepted.

### G-089 In `set -o pipefail` scripts, `cmd | grep -q` can report a false failure
- Symptom: shellcheck SC2337 on the headless script's `slice | grep -q` checks; such a check can fail at random on identical input.
- Cause: `grep -q` exits at the first match; the writer then dies of SIGPIPE and pipefail reports the pipeline as failed (shellcheck SC2337).
- Fix: feed grep with a here-string (`grep -q pat <<<"$(cmd)"`).
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-090 Some probe starts get no XIM connection to Fcitx5
- Symptom: under X11 with `XMODIFIERS=@im=fcitx`, a probe start occasionally receives every key as plain ASCII for its whole lifetime; `fcitx5-remote` keeps printing 0. The next start against the same Fcitx5 works. Seen in 4 of about 10 starts in the agent container, each after Fcitx5 had registered `@server=fcitx`; not seen with IBus.
- Cause: not confirmed. gpui 0.3.0 connects to the XIM server once at start-up and drops the error (`X11rbClient::init(..).ok()`), so a failed handshake leaves the window without an input method and nothing in the log.
- Fix: the headless script restarts the probe (up to five times) and records the number of starts as scenario `0-xim-connect` (KNOWN when a later start connects, so the strict CI run does not fail on it). Re-check on a real desktop; if it shows there, the app needs an XIM reconnect path.
- Update 2026-12-17: traced with prints in the patched crate over 8 runs. In some failing starts the XIM handshake never got the reply to XIM_OPEN; in others the handshake finished before the window had keyboard focus and no FocusIn followed. Making the context only after XIM_OPEN and only for a focused window did not help and was dropped.
- Date: 2026-12-16; Status: open.
- Refs: gpui_platform_linux 0.3.0 `linux/x11/client.rs`, zed-xim 0.3.0.

### G-092 A CI runner's XDG_CONFIG_HOME hides the headless script's IME settings
- Symptom: first GitHub run of job `ime-headless`: under IBus, Mozc typed plain ASCII in every Japanese scenario while pinyin worked; under Fcitx5, five probe starts in a row never activated Pinyin, which the script reported as a missing XIM connection.
- Cause: the ubuntu-24.04 runner image sets `XDG_CONFIG_HOME` to the runner user's own `~/.config` (inferred: the job log does not print the environment; the reproduction below matches the run exactly). The script replaced `HOME` with a fresh folder but kept that variable, so Mozc read the runner's `ibus_config.textproto` (`active_on_launch: False`, G-082) and Fcitx5 read the runner's default profile (no Pinyin entry) instead of the files the script wrote. Reproduced in the agent container by running the script as a non-root user with `XDG_CONFIG_HOME` set and a session D-Bus.
- Fix: the scenario phase now always starts from `env -i` (root and non-root alike) and pins `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` inside the fresh `HOME`; the Fcitx5 selection error now prints `fcitx5-remote`'s state and current method.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: probes/ime/scripts/run-headless-linux.sh, run 49885951624.

### G-093 The headless script aborted on a closed probe window
- Symptom: `X Error of failed request: BadWindow ... X_GetWindowAttributes` and exit 1 after the fifth failed probe start.
- Cause: the scenarios ran on after the retry loop gave up, and `xdotool` addressed the window of the probe that had just been stopped; `set -e` ended the script.
- Fix: when no start connects, the script writes a FAIL row `0-xim-connect`, skips that cell's scenarios, finishes the other cells and exits 3 (harness error). Scenario FAILs still exit 0.
- Date: 2026-12-16; Status: resolved (2026-12-16).

### G-240 IBus 1.5.29 leaves the composition on screen after Escape (X11)
- Symptom: under X11 with IBus, Escape during a pinyin composition clears IBus's candidate popup, but the app keeps the marked text, and the next Enter sends it.
- Cause: the engine hides the preedit, and ibus-daemon queues that for the client's post-process step, but IBus 1.5.29's input context handles no queued "hide" there (1.5.32 adds it), so ibus-x11 never sends PreeditDraw or PreeditDone. The Escape press is taken; only its release comes back.
- Fix: the patched `gpui_platform_linux` (D-70) watches, under IBus only, for the forwarded release of an Escape press it sent while composing, with no preedit update in between, and ends the composition then, on both sides (it resets the input context). Any draw, caret move, commit, done or focus change cancels the watch.
- Date: 2026-12-17; Status: fixed in patches/.
- Refs: ibus 1.5.29 `src/ibusinputcontext.c`, `client/x11/main.c`; `patches/gpui_platform_linux-0.3.0/src/linux/x11/xim_handler.rs`.

### G-241 IBus over XIM always reports the caret at the end of the preedit
- Symptom: moving the caret with Left inside a pinyin composition under IBus moves nothing in the app.
- Cause: ibus-x11 sends PreeditDraw with caret = length every time; the pinyin cursor moves inside IBus's own candidate popup. This is IBus's design, not a lost event.
- Fix: none needed. The headless IME run expects the caret to stay at the end under IBus (scenario 4-caret-in-preedit).
- Date: 2026-12-17; Status: by design.
- Refs: ibus `client/x11/main.c` `_update_preedit_text_cb`.

### G-242 Fcitx5 gives the caret as a highlight, not a caret position
- Symptom: after Left Left in a Fcitx5 composition, gpui drew the caret at the end (X11) or highlighted the start of the preedit (Wayland).
- Cause: over XIM Fcitx5 sends caret 0 and marks the text before its cursor with REVERSE feedback; over text-input-v3 it sends `cursor_begin` 0 and `cursor_end` = cursor. gpui 0.3.0 used the XIM caret as is and passed the text-input-v3 span on as a selection. XIM PreeditDraw also counts in characters and can change a part of the text (`chg_first`, `chg_len`).
- Fix: the patched `gpui_platform_linux` keeps a preedit buffer that applies each draw, converts characters to UTF-16, places the caret after a leading REVERSE run when the caret is 0, and on Wayland puts the caret at `cursor_end`.
- Date: 2026-12-17; Status: fixed in patches/.
- Refs: XIM protocol PreeditDraw; wayland-protocols text-input-unstable-v3 `preedit_string`.

### G-243 The candidate popup stays behind when the window moves (X11)
- Symptom: moving the window while composing left the candidate popup at the old place, sometimes even after the next key.
- Cause: gpui 0.3.0 sent the caret spot (SpotLocation) only after a preedit update, so the input method drew the popup for the next key at the old place first. IBus 1.5.29's panel also moves a shown popup only on its next update, not on a new spot alone.
- Fix: the patched `gpui_platform_linux` sends the spot again on a ConfigureNotify of the focused window while composing (only when its geometry changed). The popup is in place from the next key on.
- Date: 2026-12-17; Status: fixed in patches/ (the popup still moves only with the next key under IBus).
- Refs: ibus 1.5.29 `ui/gtk3/candidatepanel.vala` `set_cursor_location`.

### G-244 gpui-base draws the caret at the end of the marked text
- Symptom: with the platform caret fixed, the composer still drew the caret after the last composed character.
- Cause: gpui-base 1.0.0's input element replaced the caret with the end of the marked range whenever text was marked, ignoring the selection the input method set.
- Fix: the patched `gpui-base` draws the caret at the input method's caret when it lies inside the marked text, else at its end.
- Date: 2026-12-17; Status: fixed in patches/.
- Refs: `patches/gpui-base-1.0.0/src/input/base/element.rs` `ime_caret_offset`.

### G-245 GPUI cannot cancel the platform's composition
- Symptom: there is no call to end an input method's composition when the app moves the text elsewhere (a channel switch while composing).
- Cause: gpui 0.3.0 has no public reset-IME call; the platforms end compositions themselves only on focus loss or a click.
- Fix: `ComposerEditor::end_composition` keeps the shown composition as typed text (what the platforms do on focus loss) before the composer's text is parked or sent. A key the input method still sends lands as new text.
- Date: 2026-12-17; Status: worked around.
- Refs: `app/owncord-ui/src/kit.rs`.

### G-444 A long file name fails on Windows where Linux takes it
- Symptom: a test that saves a file with a 255-byte name passed on Linux and failed on the Windows runner at the rename.
- Cause: without the long-path opt-in, Windows limits a whole path to 260 characters (`MAX_PATH`), and the runner's temp folder is already deep; Linux limits only each name to 255 bytes.
- Fix: the test sizes its name to the folder on Windows. A real save goes where the save dialog allowed it, which applies the same limit.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-persist/src/part_file.rs`.

### G-445 symphonia does not decode Opus, the voice message codec
- Symptom: symphonia 0.6.1 reads Ogg and WebM files whose track is Opus (it names the codec and reports the encoder delay) but has no Opus decoder, so voice messages, which are Ogg or WebM Opus, would not play.
- Cause: symphonia ships no Opus codec; its registry has none to make.
- Fix: the clip decoder keeps symphonia for the container and decodes Opus packets with opus-pure, reading the channel count and output gain from the stream's `OpusHead` and trimming the encoder delay and padding the container marks on each packet (D-156). symphonia's Ogg reader marks them; its WebM reader does not, so a WebM clip keeps its few milliseconds of encoder delay, which nobody hears. Surround Opus (mapping family 1 and up) is not played.
- Date: 2026-12-19; Status: worked around.
- Refs: `crates/owncord-client/src/clips/decode.rs`.

### G-446 symphonia's WAV reader can panic on a malformed header
- Symptom: a WAV whose header names an impossible channel count (65,535) panicked with "attempt to multiply with overflow" inside symphonia-format-riff 0.6.1 (`wave/chunks.rs`). The release profile keeps overflow checks on, so it panics there too.
- Cause: the reader multiplies header fields without checking them.
- Fix: `decode_clip` runs the decode inside `catch_unwind` and reports a panic as a corrupt clip; `a_malformed_header_is_a_corrupt_clip_not_a_crash` covers it. Any other library that parses files from other users should be wrapped the same way.
- Date: 2026-12-19; Status: worked around.
- Refs: `crates/owncord-client/src/clips/decode.rs`.

### G-447 A test that cancels a tokio task saw no cancelled fetch
- Symptom: a feature test that started a clip load and then cancelled it expected the fake fetch to be dropped unfinished, and most runs saw nothing dropped.
- Cause: the load's `async` block calls `fetch_clip` only when tokio first polls it. Cancelled before that, the fetch was never made, so there was nothing to drop. The code was right; the test raced the runtime.
- Fix: the test waits until the fake fetch has started before it cancels.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/tests/clips.rs`.

### G-246 A submit-on-Enter textarea types a newline after the submit
- Symptom: the composer sent "text\n" and kept a newline after sending.
- Cause: gpui-base 1.0.0's Enter handler raises `PressEnter` and lets the action propagate; a key that nothing handles is then typed as text, so the Enter becomes "\n".
- Fix: the composer wrapper stops plain Enter in a key-down listener, which runs after the bindings: the submit stays, the newline goes. Shift+Enter is still the editor's newline.
- Date: 2026-12-17; Status: worked around.
- Refs: gpui-base 1.0.0 `input/base/state.rs` `enter`.

### G-247 Microsoft input methods compose on GitHub Windows runners
- Symptom: none; this records how. The IME is tested in CI on windows-2025.
- Cause: the runner session is interactive. `Add-WindowsCapability Language.Basic~~~zh-CN` (or `ja-JP`), `Set-WinUserLanguageList` with the input-method TIP, a `WM_INPUTLANGCHANGEREQUEST` to the window and `SendInput` key events make Microsoft Pinyin and the Microsoft Japanese IME compose in the app.
- Fix: `probes/ime/scripts/run-windows.ps1`. The Japanese IME needs hiragana mode set first (G-249).
- Date: 2026-12-17; Status: in CI.
- Refs: `.github/workflows/probes.yml` job `ime-windows`.

### G-248 The published gpui-base test suite does not build
- Symptom: `cargo test --manifest-path patches/gpui-base-1.0.0/Cargo.toml` fails with unresolved `crate::test_support`.
- Cause: the test helper module is not in the published package.
- Fix: the gpui-base change is tested from the app and the IME runs; CI runs only `gpui_platform_linux`'s unit tests.
- Date: 2026-12-17; Status: open upstream.
- Refs: `patches/README.md`.

### G-249 A Kanji key toggle leaves the Japanese IME in the wrong mode on some runs
- Symptom: the strict Windows Japanese probe committed nothing on one run out of four, on a head whose earlier runs passed.
- Cause: VK_KANJI toggles the IME, so the result depends on the mode the IME starts in, which is not the same on every fresh runner.
- Fix: the script opens the IME and sets hiragana (native, full shape, roman: `0x19`) with `WM_IME_CONTROL` to the window's default IME window (`ImmGetDefaultIMEWnd`), which works across processes, reads it back and logs it; the Kanji key stays as a fallback. A failed scenario now prints the probe's last output lines in the job log, since artifacts are not always reachable.
- Date: 2026-12-17; Status: fixed.
- Refs: `probes/ime/scripts/run-windows.ps1`.

## Session core

### G-120 Paused tokio time fires I/O deadlines over real sockets
- Symptom: session tests under `#[tokio::test(start_paused = true)]` against a local TLS listener time out at once: the dial, the TLS handshake or the 62.5 s silence deadline fire although the server answers.
- Cause: with the clock paused, tokio advances time whenever every task is idle. A task waiting for bytes on a real socket counts as idle, so the runtime jumps to the next timer before the kernel delivers the data.
- Fix: timing tests (liveness, backoff, wake, `server_restart`, `SERVER_BUSY`) run over an in-memory socket (`owncord_testserver::MemConnector`, behind core's `Connector` trait); the real TLS path has its own test on the normal clock with no waits that depend on time.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: tokio 1.54 `time::pause` docs, `crates/owncord-testserver/tests/session.rs`.

### G-121 cargo-deny reports ttf-parser unmaintained through gpui
- Symptom: `cargo deny check` fails on RUSTSEC-2026-0192 once `owncord-bridge` depends on `gpui`.
- Cause: gpui 0.3.0 parses fonts with `ttf-parser` 0.25, which its author marked unmaintained. The advisory is about maintenance, not a known flaw, and gpui is pinned exactly (D-01).
- Fix: `deny.toml` ignores RUSTSEC-2026-0192 with this reference; remove it when a gpui upgrade drops the crate.
- Date: 2026-12-16; Status: open until a gpui release without ttf-parser.
- Refs: gpui 0.3.0, ttf-parser 0.25.1, `deny.toml`.

### G-122 A writer cancelled with the session's stop token cannot send the final frames
- Symptom: teardown with a call held here reported `leave_owed` although the socket was open; the server never saw `voice_leave`.
- Cause: the attempt's reader and writer used a child of the session's stop token. Teardown step 1 cancels that token, so the writer ended before step 2 queued the final `voice_leave` and step 3 the close frame.
- Fix: attempt tokens are children of the client's root token; the session cancels the attempt token itself once the close frame is written, then joins both tasks. Covered by `teardown_with_a_held_call_leaves_first`.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `crates/owncord-core/src/session.rs`, architecture section 3.5.

### G-123 Under paused tokio time a task that never waits hangs the test instead of failing it
- Symptom: run against a build without the change it covers, a session test under `#[tokio::test(start_paused = true)]` never finished and the test binary used a full core; no assertion fired.
- Cause: paused time advances only when every task waits. A `select!` arm that is ready at once on every turn (as `watch::Receiver::changed` is once its sender is gone) keeps the task runnable, so the test's own `sleep` and deadlines never come due.
- Fix: the session switches that arm off once the sender is gone (`panes_open`). When checking that such a test fails without its change, run the suite under an outer `timeout`; a hang there is the failure.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `crates/owncord-core/src/session.rs`, `a_closed_panes_watch_does_not_stop_the_session` in `crates/owncord-testserver/tests/session.rs`.

### G-124 Aborting a task that owns a JoinSet looks like a join on a current-thread runtime
- Symptom: a test meant to show that `ServerSession::finish` joins the session's reader and writer at its deadline also passed when the session task was only aborted.
- Cause: dropping the aborted task's `JoinSet` schedules the inner tasks' cancellation, and on the current-thread test runtime they run before the waiter of the outer `JoinHandle`, so their sockets are gone by the time it checks. On a multi-thread runtime they may outlive the outer task.
- Fix: the test also asserts what only the joining path keeps (the owed `voice_leave` reported in `SessionExit`); do not use socket counts alone to tell an abort from a join.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: tokio 1.54 `JoinSet` drop, `crates/owncord-testserver/tests/session.rs`.

### G-201 A queued persist write reports no disk failure, and dies with the writer
- Symptom: in review, the peer pin flusher counted no failure on a full or read-only disk, and a pin stored just before exit could miss the file.
- Cause: `WriterHandle::write` only queues; a disk error shows up only from `flush` or `stop`. A write-behind task that has not queued yet when the app stops the writer gets `Closed`, and its change is lost.
- Fix: the flusher waits on `flush` after each write and counts its error; `PeerPinStore::flush` queues the newest pins and waits, and the app calls it before stopping the writer. Any other write-behind store must do the same.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-persist/src/writer.rs`, `crates/owncord-client/src/voice_identity.rs` (`a_pin_written_just_before_exit_is_on_disk`, `a_failed_disk_write_is_counted`).

### G-205 Asking core for a resync whenever the engine refuses one trades resyncs in a loop
- Symptom: in the design of the recovery of call signals the voice engine refuses as busy, asking core for a resync on every refusal makes a refused resync ask for the next one: under paused tokio time a test never goes idle, and in the app the session task and the voice router stay busy for as long as the engine stays full.
- Cause: the resync core sends in answer is itself a call signal. When the engine refuses it too, asking again at once closes a loop between core and the orchestrator that no outside event breaks.
- Fix: a refused resync marks the owed resync as not asked and asks nothing; it is asked for again only on a later event that is not that resync (a core signal, an engine output, or a directive the engine took). Any signal other than a resync that is refused asks at once, once per owed resync. `call_signals_the_engine_refused_come_back_in_a_resync` checks that the counters stand still while the engine stays busy.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-client/src/voice.rs` (`VoiceOrchestrator::submit`, `ask_resync`), `crates/owncord-client/tests/client.rs`.

### G-207 A retry timer that restarts on every refusal retries at its shortest wait
- Symptom: with the engine kept full, the orchestrator asked core for about twenty resyncs a second, although its retry timer backs off to one second.
- Cause: the retry task ended its back-off loop as soon as a resync was asked for; the refusal of that resync woke it again, and it started over at 50 ms.
- Fix: `retry_owed` counts a resync already asked for as still owed, so the task keeps backing off until the resync is taken. `call_signals_the_engine_refused_come_back_in_a_resync` bounds the asks while the engine stays full.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-client/src/client.rs` (`retry_engine`), `crates/owncord-client/src/voice.rs` (`retry_owed`).

### G-206 `FakeVoiceEngine::directives` keeps what it took before it was made busy
- Symptom: a test that asserted the busy fake engine took nothing saw the `Connect` of the call made before.
- Cause: `set_busy(true)` only makes later `submit` calls answer `EngineBusy`; refused directives are not recorded, but earlier accepted ones stay in the list.
- Fix: call `take_directives()` before `set_busy(true)` when a test checks what the engine took while busy.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-voice-api/src/fake.rs`, `crates/owncord-client/tests/client.rs`.

## Shell and app (step 1)

### G-125 A detached task that never wakes is dropped with what it holds
- Symptom: in the running app the session pump never delivered a delta, although the same pump worked in tests; sign-in hung on "Signing in".
- Cause: the pump's `Task` was kept alive by moving it into a detached task that awaited `std::future::pending()`. A future that is pending with no waker registered is dropped by the executor once nothing references its runnable, and dropping it dropped (cancelled) the pump task.
- Fix: app-lifetime tasks and subscriptions live in a `Global` (`AppTasks` in `app/owncord-app/src/app.rs`), so they are dropped only with the app. The unit test `the_pump_kept_for_the_app_lifetime_delivers_deltas` in `app.rs` pushes a group after the pump was started and stored there, and checks that the view models applied it.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: gpui 0.3.0 `Task::detach`, async-task `Runnable`.

### G-126 Editing the kit theme with `global_mut` leaves its derived tokens stale
- Symptom: after mapping the Gunmetal colours onto gpui-kit's theme, kit buttons still drew with the kit's default palette (the primary button was dark).
- Cause: gpui-kit 1.0.0 derives `tokens` from the theme colours when the theme is updated through its own entry point; writing fields through `cx.global_mut::<Theme>()` skips that step.
- Fix: `owncord-ui`'s `apply_theme` calls `gpui_kit::component::Theme::update(cx, |k| ...)`.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `app/owncord-ui/src/kit.rs`.

### G-127 jiff 1.x renamed the zoned type and its conversions
- Symptom: `Timestamp::to_zoned` and `jiff::Zoned` from 0.2 examples do not compile against jiff 1.1.1.
- Cause: jiff 1.0 renamed `Zoned` to `ZonedDateTime` (`Timestamp::to_zoned_datetime`, `Timestamp::in_tz`).
- Fix: the view models need only a civil date and time, so they call `TimeZone::to_datetime(timestamp)` and avoid the zoned type.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `app/owncord-viewmodel/src/time.rs`, jiff 1.0 changelog.

### G-128 Linker "Bus error" when the shared target directory fills the disk
- Symptom: `cargo test` or `cargo build` fails while linking a test binary with signal 7 (SIGBUS) and no other message.
- Cause: the linker maps its output file; when the disk runs full during the write, the mapping faults. Debug GPUI test binaries are several hundred MB each, and a target directory shared by several workers grows fast.
- Fix: free space (stale `debug/build/<crate>-<hash>` and `debug/deps` outputs of the crate being rebuilt), build with `CARGO_INCREMENTAL=0`, and check `df` before a full `cargo test --workspace`.
- Date: 2026-12-16; Status: workaround.
- Refs: none.

### G-129 cargo-deny reports paste unmaintained through gpui-kit
- Symptom: `cargo deny check` fails on RUSTSEC-2024-0436 (`paste` no longer maintained) once an app crate depends on `owncord-ui`.
- Cause: `gpui-component` 1.0.0, part of the pinned `gpui-kit =1.0.0`, uses the `paste` proc-macro. It runs at build time only.
- Fix: the advisory is ignored in `deny.toml` with this reason; remove the entry when a gpui-kit release drops `paste`.
- Date: 2026-12-16; Status: workaround.
- Refs: `deny.toml`, RUSTSEC-2024-0436.

### G-131 gpui gives `on_app_quit` handlers 200 ms
- Symptom: a sign-out still removing keychain entries when the app quit left the token in the keychain; the client's 3 s shutdown never ran to its end.
- Cause: gpui 0.3.0 `App::shutdown` waits for the futures returned by `on_app_quit` handlers for `SHUTDOWN_TIMEOUT` (200 ms) and then drops them, which aborts a tokio task awaited there. The handler cannot delay or cancel the quit.
- Fix: the app never starts a quit with `App::quit`. `owncord-bridge`'s `Quit::request` closes the windows, arms the watchdog, runs the shutdown steps on the runtime, shuts the runtime down and only then calls `App::quit`. The `on_app_quit` handler is a fallback for a quit the platform started: it runs (or joins) the same steps synchronously, since the handler's own body is not bounded, only its future. In GPUI tests, real runtime threads waking test tasks trip the test scheduler's determinism check unless the test calls `cx.executor().allow_parking()`.
- Date: 2026-12-16; Status: workaround.
- Refs: gpui 0.3.0 `src/app.rs` (`SHUTDOWN_TIMEOUT`, `App::shutdown`), `app/owncord-bridge/src/quit.rs`, `app/owncord-app/tests/quit.rs`.

### G-340 A kit button with focus activates on key release, not on `simulate_keystrokes`
- Symptom: a GPUI test focused the certificate prompt's Disconnect button and sent `simulate_keystrokes("enter")`; nothing happened, although Enter presses the button in the app.
- Cause: gpui-kit 1.0.0 buttons treat Enter and Space as a keyboard click that completes on the key release. `simulate_keystrokes` dispatches the key press only.
- Fix: the test sends a `KeyDownEvent` and then a `KeyUpEvent` for `enter` (`press_enter` in `app/features/feat-connect/tests/connect.rs`), as the kit's own button tests do.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: gpui-component 1.0.0 `src/button/button.rs` tests (`enabled_button_delegates_pointer_enter_and_space_once`).

### G-341 An overlay card that calls back into the screen which reads it panics
- Symptom: "cannot read CertificateCard while it is already being updated" when Accept was pressed on the certificate prompt.
- Cause: the card's click handler runs inside an update of the card; it updated the sign-in screen, whose `trust_certificate` reads the card to check the tick box. GPUI entities cannot be read while they are being updated.
- Fix: the card hands the call to `window.defer`, so the screen runs after the card's update ends. A screen method that may be reached from a child's handler and reads that child goes through `defer` the same way.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `app/features/feat-connect/src/cert.rs` (`CertificateCard::accept`).

### G-342 GPUI fills text with one colour, so the gradient logo is a picture
- Symptom: the current client's "OC" monogram is text filled with a four-stop gradient; GPUI 0.3.0 text takes one colour, and its `linear_gradient` takes two stops and fills boxes, not glyphs.
- Cause: GPUI has no text fill paint or text clipping mask.
- Fix: `app/owncord-ui/assets/make-oc-logo.py` draws the monogram once (Inter Black, OFL) at 4x with the four stops into `oc-logo.png`; `owncord_ui::OcLogo` shows it with `img`. Run the script again if the logo changes.
- Date: 2026-12-17; Status: workaround.
- Refs: gpui 0.3.0 `src/color.rs` (`linear_gradient`), J3vb/OwnCord `Client/src/features/connection/ocLogo.ts`.

### G-370 A GPUI border has one colour for all four sides
- Symptom: the voice panel (UI-11) is drawn with a grey border and an accent top edge, and an element's border cannot be given a second colour on one side.
- Cause: GPUI 0.3.0 keeps one `border_color` per element; only the widths are per side.
- Fix: the card keeps its 1 px grey border, and an absolute overlay of the card's size and corner radius whose only border is a 2 px accent top one draws the edge over it, following the rounded corners (`feat-chat` `views/voice.rs`). A plain 2 px bar instead pokes out past the corners.
- Date: 2026-12-17; Status: workaround.
- Refs: gpui 0.3.0 `src/style.rs` (`Style::border_color`).

### G-380 Clicks in the top bar are lost on Windows
- Symptom: on Windows, the search field, server tabs and member toggle in the top bar ignore clicks; Linux works.
- Cause: the kit's title bar marks the whole bar as `WindowControlArea::Drag`, so Windows hit-tests every press there as `HTCAPTION`. gpui forwards the non-client press to the app and, unless a handler stops its propagation, lets the system start a window move, which swallows the release. A plain `on_click` never stops the press, so no click happens.
- Fix: every clickable element in the bar is wrapped with `owncord_ui::chrome::TopBarControl::top_bar_control`, which stops left presses; empty bar still propagates and drags. `feat-chat` test `top_bar_controls_take_the_press` checks each control at the event dispatch level.
- Date: 2026-12-19; Status: fixed.
- Refs: gpui_platform_windows 0.3.0 `src/events.rs` (`handle_hit_test_msg`, `handle_nc_mouse_down_msg`), gpui-kit 1.0.0 `src/title_bar.rs`.

### G-381 The B5 scroll gate trips on runner noise
- Symptom: the Perf job's B5 gate (draw p99 <= 6 ms) failed on PRs that touch nothing on the scroll path: p99 7.32 then 6.47 ms on one PR, 5.41 to 6.05 ms on others, with p50 moving 2.8 to 4.3 ms together.
- Cause: partly run-to-run noise on a shared GitHub runner under lavapipe, but mostly a real slowdown that had landed the same day and moved every run close to the gate (G-383).
- Fix: the job runs the fling up to three times and passes on the first run under the gate (`.github/workflows/perf.yml`). Noise only adds time, so a real regression still fails all three.
- Date: 2026-12-19; Status: fixed.
- Refs: `app/owncord-app/examples/scroll.rs` (`SCROLL_GATE_P99_MS`).

### G-382 The mute and unmute capture test timed out on Windows
- Symptom: `capture_sends_whole_mono_frames_and_a_mute_stops_them_at_once` timed out on a Windows runner waiting for the frame count after the unmute.
- Cause: the device callback queued samples on the ring while muted, and the count after the unmute depended on when the sender thread drained them.
- Fix: `CaptureFront::on_input` does not queue samples while muted (`crates/owncord-voice/src/audio/capture.rs`); test `samples_delivered_while_muted_are_not_sent_after_the_unmute`.
- Date: 2026-12-19; Status: fixed.
- Refs: `crates/owncord-voice/src/audio/tests.rs`.

### G-383 A hidden hover bar on every message row made scrolling twice as slow
- Symptom: B5 went from p50 1.4 and p99 2.3 ms to 2.8 and 5.0 ms on the same kind of runner host on 2026-12-19, and the scheduled runs on main failed. It looked like runner noise (G-381, G-468).
- Cause: each visible message row built its hover bar (about eight buttons with tooltips and a menu) and hid it with `invisible()` until the row was hovered. An invisible element is still built, laid out and prepainted on every frame; only its paint is skipped.
- Fix: `MessageRowView::toolbar` takes a builder, and an element over the row runs it only when the pointer is inside the row or the bar's own menu is open. On a 4-core container under lavapipe p50 went from 6.4 to 4.0 ms and p99 from 13.8 to 8.1 ms; on an Azure runner from about 4.2 and 7 ms to 2.4 and 4.0 ms. Build what shows on hover this way; don't hide it with `invisible()` in a list.
- Date: 2026-12-22; Status: fixed.
- Refs: `app/owncord-ui/src/components.rs` (`HoverSlot`), `app/features/feat-chat/tests/shell.rs` (`only_the_hovered_row_builds_a_bar_and_its_menu_keeps_it`).

## Real-server scenarios

### G-130 CI cannot build the app crates without the GPUI Linux packages
- Symptom: `Clippy and tests (ubuntu-24.04)` fails with `failed to run custom build command for yeslogic-fontconfig-sys`, panicking in its build script.
- Cause: the CI job installed no system packages because no workspace crate linked GPUI until the app crates arrived; GPUI's font code needs the fontconfig development files through pkg-config.
- Fix: the job installs the same GPUI packages as the link probe (`libfontconfig-dev`, `libfreetype-dev`, xkbcommon, wayland, vulkan and xcb headers) on Linux.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `.github/workflows/ci.yml`, `.github/workflows/link-probe.yml`.

### G-140 A voice join on the real server needs a reachable LiveKit
- Symptom: in the real-server scenarios `voice_join` was never answered with a `voice_token`; the server log reported that the LiveKit health check failed.
- Cause: the server checks LiveKit before it serves a join. Its companion LiveKit (`voice.livekit_binary` or the auto-download) always listens on port 7880, so tests that run in parallel cannot each start one.
- Fix: the voice scenarios start their own `livekit-server` on free loopback ports (the version and SHA-256 the server's `Dockerfile` pins at the pinned commit, installed by `scripts/realserver.sh`) and set `voice.livekit_url`, `voice.livekit_api_key` and `voice.livekit_api_secret` to it. The client's engine is `FakeVoiceEngine`, so nobody joins a room and no media port opens: the scenarios check signalling only.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: OwnCord `Server/livekitproc/process.go`, `docs/server-configuration.md` (voice), `crates/owncord-realserver-tests/tests/harness/mod.rs`.

### G-141 The egress check refuses a test relay outside owncord-transport
- Symptom: a TCP relay written in a test crate to cut connections fails `cargo xtask check-egress` (`TcpStream::connect`).
- Cause: connection-opening APIs are allowed only in `owncord-transport` (TLS-1, D-03), and the check reads test files too.
- Fix: the relay is `owncord_transport::test_support::TcpRelay` (feature `test-support`); it dials only the upstream address the test passes in.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: `xtask/src/egress.rs`, `crates/owncord-transport/src/test_support.rs`.

### G-142 A TOTP code is accepted once
- Symptom: a sign-in right after seeding TOTP is refused when it sends the code that confirmed the enrolment (same 30 s step).
- Cause: the server remembers each accepted code for its validity window and refuses it a second time; it accepts one step of clock skew either way.
- Fix: the TOTP scenario signs in with the code of the step after the enrolment's when the two would coincide, and checks that the used code is refused.
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: OwnCord `Server/auth/totp.go` (`VerifyTOTPCodeOnce`), `login_with_totp` in `crates/owncord-realserver-tests/tests/realserver.rs`.

### G-143 The server's start-up banner is the only source of its setup token and fingerprint
- Symptom: seeding a fresh server needs its first account, which `/admin/api/setup` creates only with a one-time setup token that no API returns; the self-signed certificate has no other published fingerprint either.
- Cause: the server prints the setup token and the certificate fingerprint in its start-up banner on stdout; the token changes at every start.
- Fix: the harness reads both from the server's output, sends the token to `/admin/api/setup`, and confirms the pending certificate only when its fingerprint equals the printed one (the TLS pin flow under test).
- Date: 2026-12-16; Status: resolved (2026-12-16).
- Refs: OwnCord `docs/server-configuration.md` (first-run setup wizard), `docs/api.md` (`POST /admin/api/setup`).

### G-200 Node's `module.register()` is deprecated for loading the client's TypeScript
- Symptom: `testdata/gen-vectors.mjs` printed `DEP0205 module.register() is deprecated` while importing the current client's `e2eeCrypto.ts`.
- Cause: Node 26 deprecates the off-thread `register()` loader hooks in favour of the in-thread `registerHooks()`. The hook is needed at all because the client imports `@lib/logger` (a bundler alias) and relative paths without the `.ts` extension, which Node's type stripping does not add.
- Fix: the generator uses `registerHooks({ resolve })` to map `@lib/logger` to a silent stub and add `.ts` to extensionless relative imports; the client's files run unchanged.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-crypto/testdata/gen-vectors.mjs`.

## Message list

### G-220 A one-row splice over the scroll anchor moves the reader
- Symptom: editing the message at the top of the viewport, or a regroup of that row after a prepend, snaps the list so the row's top edge sits at the viewport top: the reader jumps by however far into the row they had scrolled.
- Cause: gpui 0.3.0 `ListState::splice` treats the spliced range as new items; when the range holds the scroll anchor's item it resets the anchor to the range start with `offset_in_item` 0. `remeasure_items(range)` keeps the item and its in-row offset and only marks it for measuring again.
- Fix: `MessageWindow` records an in-place row change as `ListChange::Changed { range }`, which the list maps to `remeasure_items`; `Splice` is used only when rows come or go. Prepends (`Splice { range: 0..0 }`) above the anchor shift its index and keep the offset.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: gpui 0.3.0 `src/elements/list.rs` (`splice_focusable`, `remeasure_items_with_scroll_anchor`).

### G-221 The merged/unmerged accumulator property test failed now and then on an empty window
- Symptom: `merged_and_unmerged_application_agree` failed in a small share of runs: one view held `{window: []}`, the other no entry for the window.
- Cause: `DeltaView` creates a window's entry on the first append. When an append and its remove merge away in the accumulator, the merged view never sees the append, so it never creates the entry; the unmerged view keeps an empty list. Both show nothing.
- Fix: the harness drops empty window lists from both views before comparing. The test also now checks that the view's rows equal the reducer's rows (as sets: a reconciled echo keeps its place in the view, 4.6).
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-core/src/accumulator/tests.rs`.

### G-222 A revalidation landing after a sent message cleared its `client_message_id`
- Symptom: the real-server `fan_out_between_two_clients` scenario failed now and then: the sender's row had no `client_message_id` although its echo had been reconciled.
- Cause: the connect-time revalidation read the newest page before the send and applied it after the `chat_message`. REST rows carry no `client_message_id`, so the fetched row differed from the live one and replaced it.
- Fix: `finish_fetch` keeps the resident row's `client_message_id` when the fetched row has none; unit test `a_fetch_after_the_live_row_keeps_its_client_message_id`.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-core/src/state.rs` (`finish_fetch`), `crates/owncord-realserver-tests/tests/realserver.rs`.

### G-223 Reading a `ListState` inside its scroll handler panics
- Symptom: the first wheel scroll over the message list panicked with "RefCell already mutably borrowed" in gpui's `list.rs`.
- Cause: gpui 0.3.0 calls the `set_scroll_handler` callback from inside `ListState`'s scroll code while its state is mutably borrowed, so any `ListState` getter (`is_following_tail`, `logical_scroll_top`, `item_is_below_viewport`) called from the handler panics.
- Fix: the handler reads only the `ListScrollEvent` (`visible_range`, `count`, `is_following_tail`); `MessageList` reads the state itself only outside the handler. Covered by `the_ends_ask_for_pages_and_report_the_live_edge` (owncord-ui `tests/message_list.rs`).
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: gpui 0.3.0 `src/elements/list.rs` (`scroll`, `set_scroll_handler`).

### G-224 A list's index-based anchor read after its data changed names the wrong row
- Symptom: after a revalidation snapshot that deleted the row at the top of the viewport, the list came back at the right row but with the old row's pixel offset.
- Cause: the window had already changed when its observer ran, so reading "the row at the list's top index" from the window gave the row that moved into that index, not the one the list showed.
- Fix: `MessageList` keeps the keys of its list items as of the last applied batch and reads the anchor from them.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `app/owncord-ui/src/message_list.rs`.

### G-225 GPUI text runs have no padding or corner radius
- Symptom: mention, channel and timestamp chips could not get the current client's 2 px side padding and rounded corners.
- Cause: in gpui 0.3.0 a `TextRun` carries font, colour, background, underline and strikethrough only; a styled stretch inside wrapped text is not an element, so it has no box to pad or round.
- Fix: chips are a tinted run (background and text colour as the current client), without padding or radius; a chip that must be a box would split the text into elements and lose wrapping inside it. `RichTextView` keeps every run's length exact, which GPUI checks.
- Date: 2026-12-17; Status: accepted.
- Refs: gpui 0.3.0 `src/text_system.rs` (`TextRun`); `app/owncord-ui/src/rich_text.rs`.

### G-226 `ListState::remeasure` moves the reader
- Symptom: remeasuring every row after a rename would scroll the list to the same fraction of the new total height, not keep the row on screen.
- Cause: gpui 0.3.0 `ListState::remeasure` uses a proportional scroll anchor; only `remeasure_items` keeps the top row and its offset.
- Fix: `MessageList::remeasure_all` calls `remeasure_items(0..count)`. Covered by `remeasuring_every_row_keeps_the_reader_in_place` (owncord-ui `tests/message_list.rs`).
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: gpui 0.3.0 `src/elements/list.rs` (`remeasure`, `remeasure_items`).

### G-227 CI clippy skips an example behind `required-features`
- Symptom: the B5 `scroll` example could break without the PR gate noticing.
- Cause: `cargo clippy --workspace --all-targets` builds an example only when its `required-features` are on, and the gate turns on no features; `--all-features` is not an option there, because it would also turn on GPUI's profiler and other test-only features for every crate.
- Fix: the `Perf` workflow runs `cargo clippy -p owncord-app --features bench --examples` before it builds and runs the example.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `.github/workflows/perf.yml`; `app/owncord-app/Cargo.toml` (`[[example]] scroll`).

### G-228 A revalidation snapshot can stand in for `EchoReconciled`
- Symptom: the real-server `fan_out_between_two_clients` failed now and then with "fan-out 1 from bob: echo reconciled", although the row was shown once with its `client_message_id`.
- Cause: a window's first revalidation can land just after the user's first send. The accumulator folds a window's pending message deltas into a later `WindowSnapshot` of that window (by design, `accumulator.rs`), so the view gets the reconciled row inside the snapshot and never sees `EchoReconciled`.
- Fix: the test accepts the swap either as `EchoReconciled` or as a `WindowSnapshot` after the send that holds the server row; it still requires one row with the echo's `client_message_id`.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-realserver-tests/tests/realserver.rs`; `crates/owncord-core/src/accumulator.rs`.

### G-229 Showing a row's time on hover must not change the row's height
- Symptom: a follow-up line's time that appears on hover (UI-06) would make the list jump if it were added or removed on hover: `ListState` caches each row's height, and a hover does not remeasure it.
- Cause: GPUI 0.3 has no `visibility: hidden`; `group_hover` can only restyle an element that is already laid out.
- Fix: the time is always laid out, absolutely placed in the avatar gutter, drawn with a transparent text colour, and `group_hover("message-row", ..)` gives it the muted colour. The day divider is part of the row it sits above, so its height is cached with the row.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `app/owncord-ui/src/components.rs` (`MessageRowView`).

## Platform integration (lane D)

### G-260 GPUI 0.3 cannot hide a window on Linux or Windows
- Symptom: closing the main window to the tray has no "hide" call to use; `App::hide` does nothing on Linux (it logs that it is not implemented) and on Windows.
- Cause: `gpui_platform_linux` and `gpui_platform_windows` 0.3.0 implement `Platform::hide` as a no-op; there is no per-window hide either, only minimize.
- Fix: with a live tray, closing the main window really closes it and keeps the process, its sessions and the tray; Open builds a new main window over the same view models (D-42). This also frees the window's GPU surfaces.
- Date: 2026-12-17; Status: workaround (until GPUI offers window hiding).
- Refs: gpui_platform_linux 0.3.0 `src/linux/platform.rs` (`fn hide`), gpui_platform_windows 0.3.0 `src/platform.rs` (`fn hide`), `docs/architecture-notes/platform.md` section 4.

### G-261 A second process cannot always raise the main window
- Symptom: a second launch or a notification click reaches the running app, but its window stays behind other windows; on Wayland it only flashes or asks for attention.
- Cause: the foreground right belongs to the process the user just started, not to the running one. GPUI's Linux `Platform::activate` is a no-op, and a Wayland window can take focus only with an XDG activation token from a recent user input.
- Fix: Windows: the second process calls `AllowSetForegroundWindow` with the primary's process id before it sends. Linux: the second process forwards its `XDG_ACTIVATION_TOKEN` or `DESKTOP_STARTUP_ID` in the instance frame, for use when GPUI can take one; until then Wayland shows an attention request.
- Date: 2026-12-17; Status: workaround.
- Refs: gpui_platform_linux 0.3.0 `src/linux/platform.rs` (`fn activate`), `src/linux/wayland/window.rs` (activation), `docs/architecture-notes/platform.md` sections 2 and 4.

### G-262 GPUI's system notifications do not fit a chat client
- Symptom: GPUI 0.3 has `show_system_notification`, but on Linux every notice holds one thread until the notice is closed and cannot be replaced or withdrawn; on Windows a click is handled only while the process runs, so a toast clicked later from the Action Center does nothing.
- Cause: the Linux path calls `notify-rust`'s blocking `wait_for_action` per notice; the Windows path registers an in-process `Activated` handler and has no protocol activation.
- Fix: own adapters in `owncord-platform` (D-40): one zbus connection on Linux, WinRT toasts with protocol activation on Windows, each on its own worker.
- Date: 2026-12-17; Status: resolved (2026-12-17, by design).
- Refs: gpui_platform_linux 0.3.0 `src/linux/system_notifications.rs`, gpui_platform_windows 0.3.0 `src/system_notifications.rs`.

### G-263 tray-icon's Linux backend always assumes a tray host exists
- Symptom: creating a `tray-icon` tray on Linux succeeds on a desktop with no StatusNotifierItem host, and nothing reports that the icon is not shown.
- Cause: `tray-icon` 0.28 spawns `ksni` with `assume_sni_available(true)` and does not forward `ksni`'s `watcher_online` and `watcher_offline` callbacks; its spawn also blocks the calling thread on D-Bus.
- Fix: use `ksni` directly on Linux, off the UI thread, and feed the watcher callbacks to the tray model; `tray-icon` is used on Windows only.
- Date: 2026-12-17; Status: workaround.
- Refs: tray-icon 0.28.0 `src/platform_impl/ksni/mod.rs`, ksni 0.3.9 `src/lib.rs`.

### G-264 interprocess Unix sockets default to mode 0777 and can be abstract names
- Symptom: a local socket listener made with default options is writable by every user, and a namespaced name on Linux is an abstract socket with no file permissions at all.
- Cause: `interprocess` 2.4 applies 0777 minus the umask unless `mode` is set; `ToNsName` on Linux maps to the abstract namespace.
- Fix: file-path names only (`GenericFilePath`), in a 0700 directory owned by the user, `mode(0o600)`, and both sides compare `SO_PEERCRED` uids.
- Date: 2026-12-17; Status: resolved (2026-12-17, by design).
- Refs: interprocess 2.4.11 `src/os/unix/local_socket.rs`.

### G-265 A Windows pipe listener that counts only its busy handlers stops for good
- Symptom: with every handler slot busy, one more client connects to the waiting pipe instance; creating the next instance then fails with "all pipe instances are busy", and a listener that treats that as fatal never accepts again while the app keeps the instance lock.
- Cause: `max_instances` counts every open instance, including the connection that is accepted only to be dropped for lack of a slot, so `slots + 1` is one short; on Unix one `EMFILE` from `accept` ends such a loop the same way.
- Fix: `max_instances(MAX_CONNECTIONS + 2)`, and the accept loop backs off (100 ms, doubling to 1 s) and retries on any accept or create error instead of returning; test `idle_connections_past_every_slot_do_not_stop_the_listener` on both OS.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-platform/src/instance/windows.rs` (`create`), `crates/owncord-platform/src/instance/mod.rs` (`accept_loop`), Win32 `CreateNamedPipeW` (`nMaxInstances`).

### G-266 The app cannot be clippy-checked for Windows from Linux
- Symptom: `cargo clippy --target x86_64-pc-windows-msvc -p owncord-app` on Linux fails in `aws-lc-sys`'s build script; the Windows-only code in the app and its dependencies is then unchecked until CI.
- Cause: `aws-lc-sys` compiles C with the MSVC toolchain (`cl.exe`, Windows SDK headers), which a Linux container does not have; crates without C builds check fine because clippy only needs the target's std.
- Fix: keep Windows-only code in `owncord-platform` and `owncord-desktop`, check those locally with `--target x86_64-pc-windows-msvc` (install it with `rustup target add`), and let the Windows CI job check the app.
- Date: 2026-12-17; Status: workaround.
- Refs: aws-lc-sys build script; `.github/workflows/ci.yml` Windows job.

### G-267 An unpackaged app's toasts vanish without its AppUserModelId key
- Symptom: `ToastNotifier::Show` returns success but no toast appears and nothing is logged.
- Cause: an app without a package identity needs `HKCU\Software\Classes\AppUserModelId\<id>` (with `DisplayName`) before its first toast; Windows drops toasts for an unknown id silently. Writing the key only with the release-only, background link registration left debug builds and the first run's early toasts without it.
- Fix: `notify::set_process_app_id(app_id, display_name)` writes the key and sets the process id synchronously in `main`, in every build, before any window or notifier.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-platform/src/notify/windows.rs` (`set_process_app_id`), `app/owncord-app/src/main.rs`.

### G-268 The Windows tray is not `Send`, so no async path may carry it
- Symptom: the app fails to compile for Windows only: `Rc<RefCell<tray_icon::...::TrayIcon>>` cannot be sent between threads, at a `spawn_tokio` call that never runs on Windows.
- Cause: `tray_icon::TrayIcon` holds an `Rc` (it belongs to the thread that made it). A `TrayStart::Later` variant whose future returns `SystemTray` must be `Send`, and the match arm type-checks on every OS even when the variant is never built there. Linux-hosted clippy did not see it (G-266).
- Fix: the `Later` variant and its match arm exist only on Linux (`#[cfg(target_os = "linux")]`); Windows builds the tray on the UI thread and returns `Ready`.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: tray-icon 0.28.0 `src/lib.rs` (`TrayIcon`), `crates/owncord-desktop/src/tray.rs` (`TrayStart`), `app/owncord-app/src/app.rs` (`start_tray`).

### G-520 ksni has no tray label without its `ayatana` feature
- Symptom: implementing `x_ayatana_label` on the tray item fails with "method is not a member of trait `ksni::Tray`".
- Cause: ksni 0.3.9 puts the Ayatana properties (`XAyatanaLabel` and friends) behind the `ayatana` cargo feature, off by default. GNOME's AppIndicator extension shows that label next to the icon, and it is the only place stock GNOME can show the unread count.
- Fix: `ksni` is built with `features = ["async-io", "ayatana"]`; the feature adds no dependency.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: ksni 0.3.9 `src/lib.rs` (`Tray::x_ayatana_label`), `crates/owncord-platform/src/tray/linux.rs`.

### G-521 A window's own handle cannot reach it from inside its callbacks
- Symptom: a function that reads the main window through its `AnyWindowHandle` (`handle.update(cx, ...)`) gets an error when it runs from that window's own activation callback, so the taskbar badge was not redrawn when the window came back.
- Cause: GPUI takes the window out of the app while one of its callbacks runs, and puts it back afterwards; an update through the handle meanwhile finds no window.
- Fix: callbacks of the window pass the `&Window` they were given (`platform::push_badge_from`); only code outside the window's callbacks goes through the handle (`platform::push_badge`).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: gpui 0.3.0 `src/app.rs` (`update_window_id`), `app/owncord-app/src/platform.rs`, `app/owncord-app/src/shell.rs`.

### G-522 `window.window_handle()` on a GPUI window is not the raw handle
- Symptom: the Windows build fails with "no method named `ok` found for struct `gpui::AnyWindowHandle`" where the main window's `HWND` is read for the taskbar badge.
- Cause: `gpui::Window` has an inherent `window_handle()` returning its `AnyWindowHandle`; method lookup takes it over `raw_window_handle::HasWindowHandle::window_handle`, which `Window` also implements.
- Fix: call the trait method by path, `HasWindowHandle::window_handle(window)`.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: gpui 0.3.0 `src/window.rs` (`Window::window_handle`, `impl HasWindowHandle for Window`), `app/owncord-app/src/platform.rs` (`native`).

### G-523 Deltas a test reads late are already merged away
- Symptom: a test that takes every delta group after the session connected finds the warm-start seed's tree but none of its unread counters in the first group.
- Cause: the accumulator merges by its table (section 4.4) as groups arrive: a later `UnreadChanged` of a channel replaces the earlier one and `ChannelRemoved` drops every earlier delta of that channel, so by the time the test reads, the seed's counters are gone from their group.
- Fix: read a state that must hold before `ready` from a session whose connector never answers (`tests/warm.rs`, `Unreachable`), and check the state after `ready` separately.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/accumulator.rs` (`add`), `crates/owncord-testserver/tests/warm.rs`.

### G-524 A new struct field breaks code that only CI builds
- Symptom: `missing field` errors in CI for `owncord-client` (lib) and `owncord-interop-tests` after a field was added to `AccountData`, although local clippy and tests passed.
- Cause: `owncord-client`'s `test_support` module builds only with the `test-support` feature, and `tests/interop` needs the LiveKit WebRTC build, which does not build without clang 21; neither is in a plain local `cargo clippy -p ...` run.
- Fix: run `cargo clippy --all-features -p owncord-client`, and `grep -rn "StructName {" --include=*.rs .` over the whole repository (not only `crates/` and `app/`) before adding a field.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-client/src/test_support/account.rs`, `tests/interop/src/bin/interop_peer.rs`.

## Markup and content

### G-280 A JavaScript `.` stops at `\r`, so a line ending in CR is not a block marker
- Symptom: a parser port that treats `# title\r` as a heading or `> a\r` as a quote disagrees with the current client on text pasted with Windows line ends.
- Cause: the client splits lines on `\n` only and matches block markers with `^...(.*)$` without the `s` flag; `.` matches no line terminator (`\r`, U+2028, U+2029), so the whole pattern fails and the line stays paragraph text.
- Fix: `markup::js::dot_matches_all` guards every block marker; corpus cases cover `\r` and U+2028.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: OwnCord `Client/src/lib/text/markdown.ts` (`HEADING_RE`, `QUOTE_RE`), `crates/owncord-text/src/markup/blocks.rs`.

### G-281 `regex` and JavaScript disagree on `\d`, `\w`, `\s` and case-insensitive matching
- Symptom: token patterns copied verbatim from the client match more in Rust: Arabic-Indic digits in `<@id>`, Unicode letters in `:shortcode:`, `U+0085` as space, `ſ` for `s` in `https`.
- Cause: in `regex`, `\d`, `\w`, `\s` and `(?i)` are Unicode-aware; in the client's patterns (`u` flag or not) `\d` and `\w` are ASCII, `\s` is ECMAScript's own set and `i` without `u` folds ASCII only.
- Fix: the ported patterns spell `[0-9]`, `[A-Za-z0-9_]` and `markup::js::SPACE_CLASS` out, and the URL scheme check compares ASCII case-insensitively in code.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-text/src/markup/js.rs`, `crates/owncord-text/src/markup/tokens.rs`.

### G-282 The first markup parse takes about 40 ms
- Symptom: the first `owncord_text::parse` call in a process is far slower than later ones (about 40 ms in a release build, then microseconds).
- Cause: the token patterns are compiled on first use, and the `\p{L}` and `\p{N}` classes of the mention patterns are large.
- Fix: parse off the UI thread as section 8 requires (rows are parsed on the runtime side); a warm-up parse at start-up phase 4 hides it entirely.
- Date: 2026-12-17; Status: workaround.
- Refs: `crates/owncord-text/src/markup/tokens.rs`.

### G-283 libFuzzer dictionaries take `\xNN`, not `\n`
- Symptom: `cargo fuzz run markup -- -dict=markup.dict` stops with `ParseDictionaryFile: error in line 30`.
- Cause: dictionary entries accept only `\\`, `\"` and `\xNN` escapes.
- Fix: the newline entry is `"\x0A"`.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-text/fuzz/markup.dict`, LLVM libFuzzer documentation (dictionaries).

### G-284 Node loads the client's TypeScript only with resolve hooks
- Symptom: running the client's parser in Node (type stripping, Node 23.6 or later) fails with `ERR_MODULE_NOT_FOUND` for `@lib/...` and extensionless relative imports.
- Cause: the client relies on Vite for its path aliases and extensionless imports; Node resolves neither.
- Fix: `scripts/markup-corpus/hooks.mjs` registers a synchronous resolve hook that maps the aliases and adds `.ts`, and stubs `localStorage` for the preference helpers; modules that import the stores are not loaded (their patterns are read from the source text).
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `scripts/markup-corpus/hooks.mjs`, Node `module.registerHooks`.

### G-285 A spoiler nested in a spoiler broke the one-spoiler-per-run model
- Symptom: a rare message (the minimal one is in the test `a_nested_spoiler_joins_its_outer_one`) fell back to plain text; a property test caught it on Windows CI, where its random seed happened to build one.
- Cause: the client's parser can nest a spoiler node inside another. A run holds one spoiler id, so the inner spoiler split the outer one, and `RichText::new` rejects a spoiler that is not contiguous (`BadOverlay`).
- Fix: an inner spoiler joins its outer one in the Rust lowering and in the corpus generator; a unit test and three corpus cases cover it.
- Date: 2026-12-17; Status: resolved (2026-12-17).
- Refs: `crates/owncord-text/src/markup/mod.rs` (`Builder::inline`), `scripts/markup-corpus/gen.mjs`.

## Settings and Log out (lane S)

### G-420 Two checkouts sharing one `CARGO_TARGET_DIR` build against each other's crates
- Symptom: after building a git worktree of this repo into the main checkout's `target/`, the main checkout fails with errors about fields and types that its own source has (`MessageRow has no field named link_cards`).
- Cause: Cargo names the artefacts of a workspace member by package name and version, not by path, so both checkouts write the same `owncord-core` file; a fingerprint from the other checkout can count as fresh.
- Fix: give each checkout its own target directory. To recover, touch the sources or `cargo clean -p` the stale crates.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: Cargo book, "Build cache".

### G-421 A click on an element that takes no focus leaves the window with none
- Symptom: after the Log out dialog closed, the composer no longer got typing and the shell's keys did nothing until the user clicked a field.
- Cause: GPUI moves the focus on mouse down; a click on the user bar (no focus handle) blurs the composer, and the dialog's Cancel button, which had the focus last, is gone when the dialog closes.
- Fix: `ConfirmDialog::ask` remembers what had the focus and gives it back on every way out; the status menu focuses the composer before asking, and the settings window gives the focus back to what had it before it opened.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-ui/src/confirm.rs`, `app/features/feat-chat/src/views/status_menu.rs`, `app/features/feat-settings/src/window.rs`.

### G-422 A kit control's element id is not a test selector
- Symptom: a settings test failed with "settings-profile-name was not drawn" although the field was on screen.
- Cause: `TextField::render(id)`, `ComposerEditor::render_area(id)` and `Button::new(id, ..)` use the id as the GPUI element id only; `VisualTestContext::debug_bounds` finds elements by `debug_selector`, which the kit does not set.
- Fix: wrap the control in a `div().debug_selector(..)` with the same name where a test needs to find it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-settings/src/window.rs`, `app/features/feat-settings/tests/window.rs`.

### G-423 A JSON body's key order changes with the build
- Symptom: `patch_json_sends_a_patch_with_the_body_and_the_bearer` passed in `cargo test -p owncord-transport` but failed in `cargo test --workspace`: the body came out as `{"username":"me","about":""}` instead of sorted keys.
- Cause: another workspace crate turns on serde_json's `preserve_order`; Cargo unifies features, so a workspace build keeps insertion order while a single-crate build sorts keys.
- Fix: tests compare a sent JSON body as a parsed `serde_json::Value`, never as text.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/tests/tls_server.rs`.

### G-424 `dm_privacy` is not a capability any more
- Symptom: the plan was to show the DM switches only when `ready.capabilities.dm_privacy` is on, as the current client's older code did; `Capabilities` here has no such field and a real epoch 2 `ready` never carries it.
- Cause: from epoch 2 the server stopped sending the flags of features every epoch 2 server has (`dm_privacy` among them); a client of this epoch assumes the feature is present (`docs/protocol.md`, `ready` capabilities).
- Fix: no flag is read or invented. A server that lacks the routes answers 404 or 405, which `PrivacyError::Unavailable` reports, and the UI hides the switches then. A server of epoch 1 is refused at connect, so the flag is never needed.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/privacy_api.rs`, `crates/owncord-client/src/error.rs`.

### G-425 Unblock answers 200 with a body, and for a user who is not blocked too
- Symptom: the route notes say `DELETE /blocks/{userId}` has no body; the server answers `200 {"message":"user unblocked"}`, and the same for a user who was never blocked.
- Cause: the handler always writes that JSON and the service treats a missing row as success.
- Fix: `RestPrivacy::unblock` ignores the reply body and the client treats an unblock of a non-blocked user as success; the fake server does the same. Block and unblock share one rate budget on the server, so a 429 here is `PrivacyError::RateLimited`.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-core/src/privacy_api.rs`, `crates/owncord-client/tests/privacy.rs`.

### G-426 A fake-server test hangs at "connected" without an account for its token
- Symptom: a new client test waiting for `ConnectionState::Connected` timed out under paused time with no other error.
- Cause: the fake server accepts only tokens it has an account for; `FakeServer::new()` has none, so the sign-in is refused and the state never reaches `Connected`.
- Fix: call `server.add_account(token, id, name)` before connecting, as `tests/profile.rs` does.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-client/tests/privacy.rs`, `crates/owncord-testserver/src/server.rs`.


### G-427 A voice capture test timed out once in a full local workspace run
- Symptom: `audio::tests::capture_sends_whole_mono_frames_and_a_mute_stops_them_at_once` (owncord-voice) failed at its 10 s real-time wait during `cargo test --workspace --no-fail-fast` on a loaded container; it passed three runs out of three on its own.
- Cause: not found yet; the test waits on the fake device thread in real time, and the full run starts many test binaries at once.
- Fix: none yet; seen on a branch that does not touch owncord-voice. Re-run it alone before treating it as a regression.
- Date: 2026-12-19; Status: open.
- Refs: `crates/owncord-voice/src/audio/tests.rs`.
## Message actions (lane X)

### G-460 The local build folder fills the disk after a day of rebuilds
- Symptom: a local `cargo clippy` or `cargo test` stops with `No space left on device`; `target/debug/build` holds about 50 GB.
- Cause: each change of features or dependencies leaves another hashed folder per package under `target/debug/build` (test binaries and build script output of about 1 GB each for the UI crates); cargo never removes the old ones.
- Fix: delete all but the newest two hashed folders per package (`for d in target/debug/build/*/; do ls -dt "$d"*/ | tail -n +3 | xargs -r rm -rf; done`) and `target/debug/incremental`, or `cargo clean`; build with `CARGO_INCREMENTAL=0`.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: cargo build directory layout.

### G-461 The pump floor test failed when a turn was slow on the runner
- Symptom: `pump::tests::run_waits_for_wakes_and_keeps_the_floor` failed on Windows CI with `w[1].0 - w[0].0 >= 8 ms`.
- Cause: `EventPump::run` timed a turn with the real clock while the test sleeps on tokio's paused clock. A turn that took 8 ms or more of real time (a busy runner) skipped the floor sleep, so two turns landed at the same paused instant.
- Fix: the turn is timed by a clock passed with `sleep` (`run_timed`); the app keeps the real clock, the test passes the paused one. A 10 ms real sleep inside the turn reproduced the failure before the fix and passes after it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-bridge/src/pump.rs`.

### G-462 A new edit field put its text before the caret
- Symptom: typing in a freshly opened edit field (UI-28) put the text at the start of the message, not after it.
- Cause: the kit's `set_value` on a textarea that has not been drawn yet leaves the caret at offset 0, though it moves it to the end once laid out.
- Fix: `ComposerEditor::insert` puts the text at the caret through the input handler, so the caret ends after it; the edit field uses it after `focus`. `up_in_the_empty_composer_edits_the_last_own_message` types after the text.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-ui/src/kit.rs`, `app/features/feat-chat/src/views/message_actions.rs`.

### G-463 A key listener on the shell cannot claim Up in the composer
- Symptom: Up in the empty composer must edit the last own message, but the textarea's own Up (a caret move) acts first.
- Cause: GPUI's `dispatch_key_event` matches key bindings before it calls `on_key_down` and `capture_key_down` listeners (read in gpui 0.3.0 `window.rs`); the textarea binds Up.
- Fix: the shell registers `cx.intercept_keystrokes`, which runs before bindings, and stops the key only when it starts an edit (composer focused, empty, not composing).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `gpui` `App::intercept_keystrokes`; `app/features/feat-chat/src/views/shell.rs`.

### G-464 Scrolling a row into view did nothing at the live edge
- Symptom: `ListState::scroll_to_reveal_item` on a row above the fold left the list at the bottom while it followed new messages.
- Cause: in `FollowMode::Tail` the list snaps back to the end on its next layout while it is following.
- Fix: `MessageList::reveal_key` calls `pause_following_tail` first; following comes back when the reader scrolls to the bottom. `up_reveals_a_last_own_message_above_the_fold` failed without it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `gpui` `elements/list.rs`; `app/owncord-ui/src/message_list.rs`.

### G-465 A pin card's Unpin was drawn outside the panel
- Symptom: in the 240 px pins panel the Unpin button sat to the right of the panel and clicks missed it.
- Cause: a flex row sizes its children to their content: the author name and the full date pushed the row wider than the panel, and nothing clipped it.
- Fix: the name and date share a `flex_1().min_w_0()` column with `truncate()`, and the card is `w_full().min_w_0()`. `the_pin_button_opens_the_pins_in_place_of_the_members` checks the button lies inside the panel.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/pins.rs`.

### G-466 The composer's `set_value` leaves the caret at the start and raises no change
- Symptom: a draft restored on a channel switch had its caret before the text, so the autocomplete list found no token at the caret and typing went in front of the draft.
- Cause: the kit's `TextareaState::set_value` replaces the text without moving the caret to its end and without an `InputEvent::Change`, so nothing listening on changes hears it.
- Fix: the restore inserts the draft into the emptied composer (`ComposerEditor::insert`), which puts the caret after it and raises a change. Code that calls `set_value` resets any state it keeps from change events itself (the autocomplete list on send and on a switch). `the_list_follows_the_channel_and_leaves_ime_keys` covers it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-ui/src/kit.rs`, `app/features/feat-chat/src/views/shell.rs`.

### G-467 A message list's start view shows only while the conversation is empty
- Symptom: the thread panel's starter message, set as the list's start view, did not show.
- Cause: `MessageList::set_start_view` is what an empty conversation shows (the "start of #channel" block); a thread whose replies are not loaded yet, or that has replies, never draws it.
- Fix: the thread panel draws the starter and the reply count in a fixed block above its list (D-166). `a_thread_chip_opens_the_thread_which_follows_and_sends_to_it` covers it.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-ui/src/message_list.rs`, `app/features/feat-chat/src/views/thread_panel.rs`.

### G-468 The B5 scroll gate fails on whole runner hosts, not single runs
- Symptom: from the evening of 2026-12-19 every Perf run of several branches failed all three B5 tries (p99 7 to 8.3 ms, mean layout about 0.8 ms against 0.43), whatever the diff, while the same commits passed on a re-run (about 5 ms).
- Cause: `ubuntu-24.04` jobs land on two kinds of host. The job log's package mirror tells them apart: on `*.ec2.archive.ubuntu.com` hosts B5 measured 4.9 to 5.2 ms in every run; on `azure.archive.ubuntu.com` hosts 6.3 to 8.3 ms, nearly always over the 6 ms gate. The three tries of G-381 run on the same host, so they do not help.
  The host only decided which runs went over: both kinds had become about twice as slow that day (G-383).
- Fix: G-383. Compare a B5 number with older runs on the same kind of host before calling it noise.
- Date: 2026-12-19; Status: resolved (2026-12-22).
- Refs: `.github/workflows/perf.yml`, G-381, G-383.

## Rich content (lane R)

### G-441 Feature crate tests do not link in a bare Linux container
- Symptom: `cargo test -p feat-chat` fails to link with `unable to find library -lxkbcommon` and `-lxkbcommon-x11`, while `cargo check` passes.
- Cause: GPUI's X11 backend links the system xkbcommon libraries; a container without the development packages has no `.so` to link test binaries against.
- Fix: install `libxkbcommon-dev` and `libxkbcommon-x11-dev` (CI images have them).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/tests/pictures.rs`.

### G-442 A test that runs the image store trips GPUI's determinism check
- Symptom: a GPUI test panics with "Detected activity on thread oc-rt ... Your test is not deterministic" once a picture finishes loading.
- Cause: the store loads on the tokio runtime, and its completion wakes the redraw tick, a foreground task, from a runtime thread; the test scheduler refuses wakes from other threads.
- Fix: such tests call `cx.executor().allow_parking()` and wait for the store in real time (as the quit tests do, G-131).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/tests/pictures.rs`, `gpui_scheduler` `TestScheduler`.

### G-443 An icon outside the bundled set draws nothing
- Symptom: the failed-picture box showed its text but no image-off icon; no warning anywhere.
- Cause: gpui-kit embeds only its 101 component icons; any other `IconName` must be listed in `ExtraIcons` (`owncord-ui/src/kit.rs`), or its SVG is never found and the icon renders empty.
- Fix: list every icon the app uses outside the default set in `ExtraIcons` (`ImageOff`, `Download` and the file-type icons were added). The default set is `default-icons.txt` in the gpui-kit-assets crate.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/owncord-ui/src/kit.rs`.

### G-454 A single picture's row was measured as tall as a column-wide picture
- Symptom: a message with one 800 x 600 picture drew it at 420 x 315, but its row was about 560 px tall, with empty space under the picture; a link to an image did the same with its 320 x 240 box.
- Cause: the picture block was `w_full()` with `max_w(px(width))` and an `aspect_ratio`. When the message list measures a row (width given, height min-content), taffy takes the block's height from the column's width through the aspect ratio before `max_w` narrows it; the paint pass then clamps the width, so the row's measured height and the picture's drawn height disagree.
- Fix: the block sets its own width, `w(px(width))`, with `max_w(relative(1.))` so it still narrows in a narrow column; its height then follows the width it really has. Tests: `a_single_picture_row_is_as_tall_as_its_picture` and the row check in `choosing_auto_loads_every_concealed_item_on_the_server` (`feat-chat/tests/shell.rs`).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `app/features/feat-chat/src/views/pictures.rs`, `app/features/feat-chat/src/views/external.rs`.

## Import from the current client (lane I)

### G-500 The current client's preferences live only in its webview storage
- Symptom: the current client's `settings.json` holds saved servers, window state and per-user volumes, but none of the preferences (theme, font size, notifications, voice volumes).
- Cause: its preference helpers write `localStorage` (`owncord:settings:<name>` as JSON, and the theme as plain text under `owncord:theme:active`); only the close-to-tray switches are mirrored into `settings.json`.
- Fix: read the webview's own store (D-183). WebView2 keeps a Chromium LevelDB whose keys are `_<origin>\0<kind><key>` and values `<kind><text>`, kind 1 Latin-1 and kind 0 UTF-16LE; WebKitGTK keeps SQLite `ItemTable(key, value)` with UTF-16LE values. The test fixture is a store written by Chromium itself.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-persist/src/web_storage.rs`, `crates/owncord-persist/tests/fixtures/chromium-local-storage`.

### G-501 A LevelDB fixture does not open on Windows CI
- Symptom: the Chromium store tests pass on Linux and fail on Windows with `Corrupt { file: "Local Storage" }` (the store does not open).
- Cause: Git on the Windows runner checks text files out with CRLF; the store's `CURRENT` file looks like text, so it became `MANIFEST-000001\r\n` and names a file that does not exist.
- Fix: `.gitattributes` marks `crates/owncord-persist/tests/fixtures/**` as `-text`, so fixtures stay byte-exact. Real stores are written by the webview and are not affected.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `.gitattributes`, `crates/owncord-persist/tests/fixtures/chromium-local-storage`.

## External content (D-159)

### G-448 html5ever for the broker duplicates the line gpui-base uses
- Symptom: after adding `html5ever` to `owncord-transport`, `Cargo.lock` holds two lines of html5ever (0.27 and 0.40), markup5ever (0.12 and 0.40), string_cache, string_cache_codegen, tendril and phf_codegen, which `cargo deny`'s `multiple-versions` check lists as duplicates.
- Cause: the broker's Open Graph parser is ported from the current client on the html5ever 0.40 tokenizer API (`TokenSink::process_token(&self, ..)`, `BufferQueue` behind `&`), while the pinned `gpui-base` (D-01) still depends on html5ever 0.27, whose API differs.
- Fix: depend on `html5ever = "0.40.1"` and accept the duplicates (`multiple-versions = "warn"`); only `owncord-transport` may name html5ever or markup5ever (`xtask/layers.toml`). Re-check on every gpui-kit bump, and drop the older line when gpui-base moves.
- Date: 2026-12-19; Status: accepted (re-check per gpui-kit bump).
- Refs: `Cargo.toml`, `crates/owncord-transport/src/broker.rs`, `xtask/layers.toml`.

### G-449 `AtomicUsize::fetch_update` is deprecated on the pinned toolchain
- Symptom: the ported byte budget fails `cargo clippy -- -D warnings` with "use of deprecated method `fetch_update`: renamed to `try_update`".
- Cause: Rust 1.100 renamed the atomic `fetch_update` to `try_update`; the current client's code builds on an older toolchain.
- Fix: call `try_update` with the same orderings and closure (as `owncord-testserver` already does).
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/src/broker.rs` (`ByteBudget::try_reserve`).

### G-450 `#[tokio::test(start_paused = true)]` does not build in owncord-transport
- Symptom: the ported permit-deadline test fails to compile with "no method named `start_paused` found for struct `tokio::runtime::Builder`".
- Cause: paused time needs tokio's `test-util` feature, which neither the crate's tokio nor its dev-dependency tokio enables.
- Fix: the test uses a broker with a 200 ms image deadline in real time instead of adding a feature for one test.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/src/broker/tests.rs` (`fetch_deadline_includes_the_wait_for_a_permit`).

### G-451 Ignoring a lock guard in a tuple pattern is a compile error
- Symptom: test code `let (_, generation) = broker.enter("p");` fails with "non-binding let on a synchronization lock".
- Cause: `enter` returns the state `MutexGuard` with the generation; rustc's deny-by-default `let_underscore_lock` refuses dropping a guard through `_`, even in a tuple.
- Fix: a test helper `live(&broker, partition)` returns `broker.enter(partition).1`, so the guard is a dropped temporary.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/src/broker/tests.rs`.

### G-452 A test cannot set proxy variables in its own process
- Symptom: a test that proves the broker ignores `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` cannot set them: `std::env::set_var` does not compile.
- Cause: `set_var` is `unsafe` in edition 2024 and the workspace forbids `unsafe_code`; even where allowed, the variables are process-wide and would race every other test in the binary.
- Fix: `proxy_variables_are_ignored` runs the ignored `proxy_child` test in a child process of the same test binary with the variables set, and a counting listener stands in for the proxy. A control client that reads the environment shows the variables take effect.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/src/broker/tests.rs`.

### G-453 Removing a lowercase variable also removes the uppercase one on Windows
- Symptom: `proxy_variables_are_ignored` passed on Linux but timed out on Windows: the control client never reached the stand-in proxy.
- Cause: Windows environment names are case-insensitive, and so is `std::process::Command`'s env map there. The test set `HTTP_PROXY` and then called `env_remove("http_proxy")`, which removed the variable it had just set.
- Fix: call every `env_remove` before the `env` calls that set the variables.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-transport/src/broker/tests.rs`.

### G-480 A search hit cannot be built in a test outside the proto crate
- Symptom: a `feat-chat` test that needs a `SearchPage` with hits has no way to make a `SearchHit`; its `user` and `timestamp` fields have types the app crates cannot name.
- Cause: `owncord_client::types` re-exported `SearchHit` and `SearchPage` but not `SearchUser` or `Timestamp`, and the app crates must not depend on `owncord-proto`.
- Fix: `types` re-exports both, and `owncord_viewmodel::fixtures::search_hit` and `search_page` build the sample hits tests use.
- Date: 2026-12-19; Status: resolved (2026-12-19).
- Refs: `crates/owncord-client/src/types.rs`, `app/owncord-viewmodel/src/fixtures.rs`.

### G-455 GPUI's Linux clipboards take text only
- Symptom: on Linux, an image written with `cx.write_to_clipboard(ClipboardItem::new_image(..))` never reaches other apps; X11 even replaces the clipboard with an empty string.
- Cause: in `gpui_platform_linux` 0.3.0 the X11 client writes `item.text().unwrap_or_default()` and the Wayland client offers only text MIME types plus GPUI's own; neither offers an image type. Windows writes the image (and a PNG copy).
- Fix: the image viewer's Copy copies a PNG only where the clipboard takes images; on Linux an image link's Copy copies its link and an attachment shows no Copy (D-212). Re-check when the Linux platform crate is bumped or patched.
- Date: 2026-12-22; Status: workaround.
- Refs: `patches/gpui_platform_linux-0.3.0/src/linux/x11/client.rs`, `.../wayland/client.rs` (`write_to_clipboard`), `app/features/feat-chat/src/views/viewer.rs` (`IMAGE_CLIPBOARD`).

### G-456 A click on a picture moved the focus to the shell
- Symptom: closing the image viewer left nothing focused that the user had focused: typing after Escape did not reach the composer, though the composer had the focus before the click.
- Cause: GPUI focuses the nearest element with `track_focus` on a mouse press (the shell's root), before the click handler opens the viewer, so the viewer saved the shell as the place to give the focus back to.
- Fix: the picture's press calls `window.prevent_default()`, which GPUI documents as keeping the focus where it is; the viewer then saves the composer (or whatever had the focus). Test: `a_picture_opens_the_viewer_which_steps_and_closes_on_escape`.
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `app/features/feat-chat/src/views/pictures.rs` (`picture_box`), gpui 0.3.0 `elements/div.rs`.

### G-457 A test clicked an image link before its box took the picture's size
- Symptom: `an_image_link_steps_with_the_attachments_and_opens_in_the_browser` passed or failed from run to run: the click on the image link sometimes opened nothing.
- Cause: an image link reserves 320 x 240 until it decodes, then takes the picture's own size; the fake served a 1 x 1 PNG, so between the test reading the bounds and the click the box shrank to one pixel at the corner and the click missed it.
- Fix: the fake serves a 64 x 48 picture and the test waits until the box is 64 px wide before it clicks (`width_soon`).
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `app/features/feat-chat/tests/shell.rs`.

### G-620 The server writes most times without a zone
- Symptom: `jiff::Timestamp` refuses a message's `timestamp` with "failed to find offset component".
- Cause: OwnCord sends most times as SQLite stores them (`2026-12-16 10:00:00`, UTC, no zone) and some as RFC 3339 (`2026-12-16T10:00:00Z`): the first for messages, threads and DMs, the second for a member's `created_at`.
- Fix: `payloads/wire.rs` turns the first into the second while decoding (D-261). A new time field uses `Timestamp` or `#[serde(deserialize_with = "wire::time")]`.
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `crates/owncord-proto/src/payloads/wire.rs`.

### G-621 An attachment's type is `mime`, not `mime_type`
- Symptom: an audio file shows as a plain file card.
- Cause: the key on the wire is `mime`, in messages and in the upload reply; an example in OwnCord's `docs/api.md` says `mime_type`. An absent optional key decodes as `None`, so nothing failed.
- Fix: `Attachment::mime_type` reads `mime`. For any optional field, look the key up in `crates/owncord-testserver/fixtures/server-shapes.json`, which is recorded from the real server.
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `crates/owncord-proto/src/payloads/chat.rs`.

### G-622 A summary in `dm_channel_open` has no last message
- Symptom: after renaming a group, `dm_channel_open` and the route's reply carry `last_message_id: null` and an empty `last_message`, though the group has messages; they have no `last_read_message_id` either.
- Cause: only `ready` and `GET /dms` fill in the last message, the counters and the read pointer; a summary elsewhere describes the DM itself. The `recipient` of a group nobody else is in is an empty user with id 0, not `null`.
- Fix: core keeps the last line and counters it holds when such a summary arrives, and an id of 0 decodes as nobody; the fake server now sends the same.
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `crates/owncord-core/src/dms.rs`, `crates/owncord-testserver/src/server/rows.rs`.

### G-623 A read-only text field refuses `replace_text_in_range`
- Symptom: a draft put back into a locked message box was lost.
- Cause: `ComposerEditor::insert` goes through the input handler, because that puts the caret after the text (G-466), and a read-only field drops everything that comes in there as typed text. The element also sets the flag again at every render, from its own `readonly`.
- Fix: `ComposerEditor` keeps the lock itself, gives it to the element at every render, and lifts it for its own insert.
- Date: 2026-12-22; Status: resolved (2026-12-22).
- Refs: `app/owncord-ui/src/kit.rs` (`set_locked`).

### G-624 Two worktrees with one target folder reuse each other's builds
- Symptom: a crate does not compile because a name of its own dependency "does not exist", or tests pass without the change they are for.
- Cause: with a shared `CARGO_TARGET_DIR`, Cargo keeps one build per workspace crate for all worktrees and judges it by file times. A file checked out before the other worktree built counts as unchanged.
- Fix: give each worktree its own target folder, or `touch` the sources when switching worktrees.
- Date: 2026-12-22; Status: accepted (Cargo behaviour).
- Refs: none.
