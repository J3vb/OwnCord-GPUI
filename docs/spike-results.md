# Spike results

Measurements and probe outcomes, each with the machine, OS and build used.
Newest first.

---

## Week 1: E2EE voice interop probe (2026-12-16)

**Question** (architecture section 14): can a Rust program on
`livekit =0.13.0`, unpatched, join an OwnCord voice channel next to a
current-client user, run OwnCord's E2EE key exchange, and both hear each other
with no key errors, on Linux and Windows?

**Answer so far: yes on Linux** (observed, details below). **Windows: build
job added, not yet run; the live check needs a human** (list at the end).
D-07's fallback (the current client's livekit 0.10 + patch) is not needed on
the evidence so far.

### What was built

`probes/voice-interop/` (own Cargo package and workspace, throwaway):

- `src/e2ee.rs`: the E2EE port on aws-lc-rs (reusable
  `agreement::PrivateKey`, ECDSA P-256 fixed signatures, HKDF-SHA256,
  AES-256-GCM): announce signature over
  `"owncord-voice-e2ee-announce-v1" || decimal user id || raw ephemeral key`,
  offer wrap/unwrap v1, v2 (key slot + stage flag) and v3 (sender/recipient
  bound HKDF info), all receive checks (version, slot <= 1, reserved flags).
  Frame key = UTF-8 bytes of the base64 room key text (G-018).
- `src/main.rs`: REST sign-in, WebSocket `auth` with `epoch: 2` and a fresh
  per-device `identity_public_key`, `voice_join`, `voice_token`, announce
  (`key_slots` and `bound_offers` true), holder role from `is_key_holder`
  (stands down on a lower id; takes over when the holder leaves), offers per
  peer with the layout the peer announced, epoch rollback check, staged
  rotation into the other slot with the 2 s switch, rotation on leave and an
  optional rotation timer, every key error printed as a JSON line.
- `src/media.rs`: livekit 0.13 room with GCM frame E2EE (the deprecated
  `e2ee` field, G-058), ratchet window 0, failure tolerance -1, separate
  publish/subscribe peer connections; a 440 Hz sine (amplitude 8000)
  published as the microphone; every remote audio track decoded and its RMS
  reported each second.
- `src/tls.rs`: certificate pin (`--pin`, SHA-256 of the leaf) for REST, the
  WebSocket and, through livekit-net's `set_ws_client` hook, LiveKit
  signalling via the server's `/livekit` path.
- `testdata/vectors.json` from `testdata/gen-vectors.mjs`: WebCrypto
  (Node 26) golden vectors; `cargo test` verifies a WebCrypto announce
  signature and unwraps WebCrypto v1/v2/v3 offers (5 tests pass).
- `harness/`: a Playwright spec and config that run inside an OwnCord
  checkout on OwnCord's own fullstack fixtures (real `chatserver`, real
  `livekit-server` 1.13.11, the production web bundle in Chromium, which is
  the same livekit-client E2EE path the Windows client runs in WebView2), and
  `run.sh` to set it up.
- `.github/workflows/probes-voice.yml`: build, fmt, clippy, test and release
  artifacts on ubuntu-24.04 and windows-2025; on Linux the interop job runs
  the harness against J3vb/OwnCord at the commit below.

### Environment of the observed runs

- Machine: cloud container, Intel Xeon @ 2.30 GHz, 4 vCPU, 15 GiB RAM,
  Ubuntu 24.04.5 LTS, no audio device.
- Rust 1.97.0; livekit 0.13.0, libwebrtc 0.5.0, webrtc-sys 0.4.0 with
  libwebrtc `webrtc-a6e4448` (linux-x64-release, SHA-256 checked),
  clang 21.1.8 (LLVM release tarball), aws-lc-rs 1.20.0 / aws-lc-sys 0.48.0,
  rustls 0.23.49.
- OwnCord J3vb/OwnCord `43bfd23e3376bb3ba1f2f7380387c71fca5fe7f6`
  (client 3.0.0, Go 1.27.3 server), livekit-server 1.13.11 (OwnCord's
  pinned archive), Chrome for Testing 158.0.8127.88 headless.
- Probe release binary: 44.6 MB (Linux x64, not stripped); cold release
  build of the probe crate after dependencies: 127 s.

### Results (all observed in this container)

All runs are Playwright runs of `harness/gpui-probe.spec.ts`; every run listed
passed, none failed (earlier runs that failed while the harness was being
written are not counted: a missing rustls provider, G-061, and the input
gate, G-063).

| Case | Runs (debug / release probe) | Result |
| --- | --- | --- |
| Web client (alice, user 1) is key holder; probe (user 3) joins | 12 (8 / 4) | all pass |
| Probe is key holder (signs in as user 1), web client (bob) joins; probe rotates every 6 s in key slots (4 staged rotations per run, epochs 2-5, slots 1/0 alternating) | 12 (8 / 4) | all pass |
| Negative control: probe uses a wrong frame key | 6 (2 / 4) | all pass (nothing decodes either way) |
| Two probes, self-signed TLS server, `--pin`, LiveKit via `wss://.../livekit` (pinned hook); holder leaves, the other takes over and rotates | 2 (1 / 1) | all pass |

Numbers over all passing runs:

- Probe hears the web client's 660 Hz fake microphone (sine, amplitude 8000,
  RMS 5657): median decoded RMS per call 5578-5677 over 28 heard tracks;
  lowest single second after the first 2 s: 5489 (no dip during rotations).
- Web client decodes the probe's 440 Hz tone: `totalAudioEnergy` gain
  0.3034-0.3052 per 5 s (12 runs), i.e. audio level about 0.246 =
  8000/32768, the tone's peak; per 2 s window after rotations 0.1209-0.1263
  (72 windows, every one non-zero).
- Key exchange: 34 probe summaries, `key_errors` 0 in all; every announce
  verified against the announced device identity key
  (`announces_unverified: 0`); offers were v3 in both directions;
  `server_errors: 0`; every frame cryptor state `Ok`; the web client logged no
  E2EE warning or error on the console in any of 24 calls (filter
  `E2EE|decrypt|encryption|InvalidKey|MissingKey`).
- Negative control: the web client decoded 0 samples from the probe in 5 s
  (6/6); the probe decoded RMS 0 from the web client after its first second
  (one first second read 110) and listed it under `silent_peers`; no
  `E2eeStateChanged` error arrived (G-060).
- Linking aws-lc-sys next to libwebrtc's BoringSSL: links and runs on Linux
  (G-016, Linux half). ring is only a build dependency (G-062).

Not covered here: the Linux native client of the current release (livekit
0.10 + patch) as a peer; the Windows Tauri app itself; real audio devices;
NAT/remote LiveKit; reconnect and resume paths; video.

### What still needs a human on Windows

1. Run the `Probe - voice interop` workflow (push or `workflow_dispatch`) and
   check the `windows-2025` build job: fmt, clippy, `cargo test`, release
   build with `+crt-static` (G-023) and aws-lc-sys next to libwebrtc
   (G-016, Windows half). Record the result here. If the link fails, switch
   `src/e2ee.rs` and `src/tls.rs` to the D-05 fallback (RustCrypto for E2EE).
   Pin the Windows libwebrtc digest (G-059).
2. On a Windows 10/11 PC with the current OwnCord Windows app: start an
   OwnCord server with LiveKit (same commit as above, or a release of it),
   either on that PC (the probe then uses `direct_url`) or on a LAN host with
   a self-signed certificate (probe: `--pin <sha256 of the leaf>`;
   LiveKit goes through `/livekit`, add `--via-proxy` if `direct_url` is
   loopback-only on the server host).
3. Create two accounts: `A` for the Windows app, `P` for the probe. Run the
   two cases and record each probe summary line:
   - app is holder: `A` must have the lower user id; `A` joins the voice
     channel first, then
     `voice-interop-probe.exe --server https://HOST:PORT --pin PIN --user P --channel NAME --secs 60`
     (password in `OWNCORD_PROBE_PASSWORD`).
   - probe is holder: use accounts where `P` has the lower id; start the probe
     with `--rotate-secs 10 --secs 90` first, then join with the app.
   Pass: probe exit code 0 (`pass: true`, `key_errors: 0`, empty
   `silent_peers`, `median_rms` well above 300 while `A` speaks or with
   input sensitivity at 100, G-063), the app plays a steady 440 Hz tone for
   the whole call including across rotations, its call badge stays secured,
   and its diagnostics show no decrypt errors.
4. Same two cases with the probe itself running on that Windows PC against
   the Windows app (proves the probe's Windows audio path and libwebrtc
   runtime, not only its build).
5. Optional: repeat case 3 with the current Linux desktop app (native voice,
   livekit 0.10 + patch) as the peer.

### How to rerun on Linux

```
eval "$(probes/voice-interop/scripts/linux-toolchain.sh)"
(cd probes/voice-interop && cargo build --release)
probes/voice-interop/harness/run.sh <OwnCord checkout> \
  probes/voice-interop/target/release/voice-interop-probe
```
