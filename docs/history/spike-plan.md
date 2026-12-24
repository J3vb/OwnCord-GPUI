# OwnCord-GPUI spike plan

Plan for a 3 to 4 week spike that decides whether a native Rust + GPUI desktop client for OwnCord is worth building.

## Goal

In 3 to 4 weeks, find out whether a Rust + GPUI desktop client is worth building.
The spike is throwaway-quality UI on top of a core that is built to last.
The Tauri client in J3vb/OwnCord is not touched.

## Scope

1. Sign in to a real OwnCord server (TOFU certificate pinning as today).
2. Server list, channel list, message list with markdown, composer that sends.
3. Live updates over the WebSocket, reconnect and resume.
4. Join one voice channel with E2EE, audio only, on Windows and Linux.
5. A scroll test with 10,000 messages.

Out of scope: video, screen share, DMs, settings, updater, installers.

The architecture (crate layers, threading, state model, security requirements,
roadmap) is in `docs/architecture/README.md`. The window layout is option D
(decision D-27 there): one merged top bar, the channel tree with voice
participants under their channel, the voice panel above the user bar, the
member list on the right, and DM tabs with a Direct button at the bottom right.
The spike builds the shell skeleton of that layout.

## Pass marks (all must pass to go on)

| Check | Pass |
| --- | --- |
| Idle RAM, one server, after 10 min | Clearly below the Tauri client on the same PC (measure both) |
| Cold start to channel list | Clearly faster than the Tauri client |
| IME | Chinese/Japanese IME composes and sends a message on Windows and Linux |
| Voice | E2EE call with a Tauri client user: both hear each other, no key errors |
| Scroll | 10,000 messages scroll without visible stutter |

Screen reader support is not a goal of this client, so it is not a pass mark.

If IME or E2EE voice interop fails with no clear fix upstream, stop and report.
Both are probed in week 1 (see Order of work), before the rest is built.

## Repo layout

```
OwnCord-GPUI/
  CLAUDE.md            own rules (below)
  Cargo.toml           workspace
  crates/
    owncord-proto/     types generated from OwnCord protocol/schema.json (pinned commit)
    owncord-core/      REST + WS client, session, reconnect, state; no UI
    owncord-voice/     LiveKit session, ported from Client/src-tauri/src/native_voice
  app/                 GPUI shell
  docs/measurements.md
```

## Rules for the spike repo (go into its CLAUDE.md)

- Never write the maintainer's real name; credit @J3vb.
- Name no origin for feature ideas other than @J3vb.
- The protocol contract is OwnCord's `protocol/schema.json`. Never hand-edit generated types; regenerate.
- Code copied from J3vb/OwnCord keeps its licence header and notes the source path.
- Pin gpui and livekit versions exactly.
- Base branch `main`, PRs only, squash merge. CI: fmt, clippy -D warnings, tests on Windows and Linux.
- Measurements go in docs/measurements.md with the PC, OS and build used.

## Pre-flight (per OwnCord's rule, for the first code PR)

- **Affected files:** the workspace above, created new. Nothing in J3vb/OwnCord.
- **State mutations:** secret store entry for the session token (separate app id from the Tauri client, so the two never share or clobber keys); TOFU pin file in the spike's own config folder; no server-side changes.
- **Two edge cases handled and tested:**
  1. Network drop in the middle of a resume: the core retries with backoff and never shows a gap in the message list.
  2. Tauri client and spike signed in as the same user at the same time: both stay connected (multi-device sessions). One call per account: joining voice in one moves the call there, and the other shows "in a call on another device" and does not rejoin by itself.

## Order of work

0. Week 1, in parallel with step 1, two throwaway probes that can stop the spike early:
   - IME: a minimal GPUI window with a gpui-kit input; Chinese and Japanese IME compose and commit on Windows, Linux X11 and Linux Wayland.
   - E2EE voice interop: a minimal program on the pinned LiveKit SDK joins a voice channel next to a Tauri client user; both hear each other with no key errors, on Windows and Linux.
1. owncord-proto generator + owncord-core sign-in and WS, with tests against the OwnCord server in Docker.
2. GPUI shell (option D skeleton): lists and composer. Measure RAM and start time early (week 1-2).
3. owncord-voice: port Linux native voice, add Windows audio, E2EE interop test.
4. Scroll test, results write-up, go/stop decision by @J3vb.
