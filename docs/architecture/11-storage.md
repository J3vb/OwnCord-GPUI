# 11. Persistence

## 11.1 What is stored where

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
| The music players seen on this computer, and the ones whose songs stay private | `<config>/players.json` | versioned JSON | owner-only; never sent, a server gets the one song shown |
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

## 11.2 Writes and migrations

- Documents are written through the persist writer: `tempfile` in the same
  directory, `fsync`, rename, directory `fsync` on Linux; one writer process
  (single-instance lock). Four writers make their own atomic write, each safe
  and ordered by itself: the picture cache (`owncord-persist/src/files/blobs.rs`,
  its own lock), the unsent messages and the warm-start snapshot
  (`owncord-client/src/unsent.rs` and `warm.rs`, their own save order) and the
  graphics card mark (`owncord-client/src/graphics.rs`, written before the
  writer exists). Cached pictures and `run.json` are written the same way but
  without the `fsync` steps (D-561).
- JSON documents carry `version`; migrations are ordered pure functions with
  tests from real old files. A newer document is opened read-only and the user
  is told. Unknown keys are preserved.
- The warm-start snapshot is disposable: newer or corrupt means move aside
  and rebuild from the server. Unreadable outbox entries are reported.
- Debounced writes: settings 500 ms; snapshot at most every 30 s (every 5 min
  when only unread counters moved) and on exit.

## 11.3 Encryption at rest

- Secrets: keychain only (KEY-1..4).
- Drafts and outbox text: sealed with AES-256-GCM under a random per-(server,
  account) key in the keychain; no keychain, no persisted drafts or outbox.
- No message bodies are stored on disk (O-08); history is memory-only, as in
  the current client. SQLite returns only when local search or an offline
  cache is scoped.
- No SQLCipher (second crypto stack).

## 11.4 Data from the current client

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
