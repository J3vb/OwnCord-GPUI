# Platform integration: single instance, deep links, tray, notifications

Design note for phase 1 lane D (architecture section 14). It fixes the
interfaces the lane builds against: `PlatformEvent`, the deep-link grammar,
the single-instance protocol, the tray model and the notification path.
Requirements it meets: DL-1..DL-4, OPN-2, REN-8 (section 7), D-19, D-26.
Decisions: D-40..D-43. Reuse (section 17): the current client's
`notification_bus.rs` and `message_notification.rs` are the model for the
two notification adapters. Update this file in the PR that changes any of
it.

## 1. Flow and layering

```
 OS / other process                  owncord-platform (adapters)          owncord-app (UI thread)
 ───────────────────                 ───────────────────────────          ──────────────────────
 second launch ── local socket ───►  InstanceServer (tokio task) ─┐
 tray click / menu ── SNI / Win32 ─► Tray                         ├─► PlatformEvents ──► dispatch:
 notification click (Linux) D-Bus ─► LinuxNotifier                ┘   (bounded, 32)      window, Navigator,
 notification click (Windows) ─ protocol launch = a second launch ┘                      quit
 owncord-client notify policy ─ Notice ─► Notifier::show (adapter worker, never blocks)
```

- Every adapter offers `PlatformEvent`s to one bounded queue
  (`PlatformEvents`, capacity 32, `try_send`; a full queue drops and counts).
  Nothing OS-side waits on the UI.
- The app drains the queue on one foreground task held in `AppTasks` (D-36).
  Only the app touches windows and the `Navigator`.
- Events carry validated values only: a parsed `DeepLink`, a `TrayCommand`, a
  `NoticeTarget`. Raw URLs and D-Bus strings stop at the adapter.
- Layering (section 2.4): the app reaches the adapters only through
  `owncord-client::platform`, a facade that re-exports the `owncord-desktop`
  types and wraps the `owncord-platform` constructors. Types live in
  `owncord-desktop` (`PlatformEvent`, `Notice`, `Notifier`, `TrayModel`) and
  `owncord-text` (`DeepLink`).

## 2. Single instance (DL-3, DL-4; D-41)

Decided in `main` before logging, the runtime, the client or GPUI start, so a
second launch touches no saved file of the primary and exits in milliseconds.

| | Linux | Windows |
| --- | --- | --- |
| Lock | `flock(LOCK_EX \| LOCK_NB)` on `instance.lock` in the instance dir | named mutex `Local\com.owncord.native.<user SID>` |
| Data lock | `data.lock` in the data folder, locked for the same time (`File::try_lock`); left out where the file system has no locks | the same |
| Held | the lock fd lives until process exit (never dropped with the listener) | the mutex handle lives until process exit |
| Instance dir | `$XDG_RUNTIME_DIR/com.owncord.native/` (0700); without `XDG_RUNTIME_DIR`, the owner-only data dir; refused unless a real directory owned by the user with mode 0700; the socket path must fit 108 bytes | none |
| Channel | Unix socket `instance.sock`, a file-path name (never an abstract name), mode 0600; bound only by the lock holder after unlinking a stale file | pipe `\\.\pipe\com.owncord.native.<user SID>.<session id>` (pipe names are machine-wide, the mutex is per session) with an explicit DACL for the user's SID only; remote clients rejected; up to 6 instances (4 busy, 1 refused, 1 waiting) |
| Peer check | both sides compare `SO_PEERCRED` uid with their own | the secondary resolves `GetNamedPipeServerProcessId`, compares that process token's user SID with its own, then calls `AllowSetForegroundWindow(pid)` |

Library: tokio's own `UnixListener` (with `peer_cred`) and Windows named
pipes (`ServerOptions` with `first_pipe_instance`, `reject_remote_clients`
and a raw security descriptor), already in the tree, instead of
`interprocess`; the locks are a few direct OS calls in
`owncord-platform::instance`. A second launch runs a current-thread
runtime only for its exchange.

Frame v1, one request per connection: `u32` little-endian length, then the
payload, at most 4 KiB. Payload = version `1`, kind (`1` activate, `2` open
link), `u16` LE length + activation token (0-256 bytes printable ASCII,
`XDG_ACTIVATION_TOKEN` or `DESKTOP_STARTUP_ID` of the secondary; empty on
Windows), then for kind 2 the link as UTF-8. Reply = one byte: `1` accepted
(sent only after the event was queued), `2` shutting down, `3` busy (queue
full). The primary serves at most 4 connections at once with a 2 s deadline
each; malformed input is closed without a reply. The primary parses the link
again: the secondary is not trusted.

Secondary: take the lock without waiting; if it is held, connect, send,
read the reply (2 s per exchange). After a failed exchange (no listener
yet or any more, a dropped connection, no reply) or reply `2`, try the lock
again, then retry every 100 ms: up to 6 s from the start when there is no
listener or the reply is `2`, up to 2 s when a connected primary stays
silent. Taking the lock makes it the primary with the same command line; a reply from whichever process holds the lock by then ends the
wait, so two launches during one quit end in one primary. Reply `1` or `3`,
or no answer: exit 0 (no answer logs to stderr). It never runs beside a
live primary. The primary switches to reply `2` when the quit sequence
starts, on every quit path (`Quit::on_start`), and keeps the lock until the
log is flushed. On Windows the lock and channel are per logon session; a
machine-wide name would let another user hold it first and stop this user's
app from starting. Accept failures (no descriptors or pipe instances left) back
off and retry; the listener never stops on its own.

Two launches can miss each other's instance lock: the same user signed in to
two Windows sessions at once (only where Windows allows several sessions per
user), or a Linux start without `XDG_RUNTIME_DIR` (`su`, some `ssh -X`
set-ups). Both would write the same files from their own memory, so the lock on
the data folder decides then: the later launch gets no answer and does not run.

Command line: `owncord-native` (activate), `owncord-native -- <url>`, or
`owncord-native --minimized` from the login entry (section 4, D-361).
Anything else is logged and treated as activate. Registered handlers pass
the URL as the single argument after `--` (DL-3).

## 3. Deep links (DL-1, DL-2)

Grammar (`owncord-text::deep_link`), the current client's routes under this
client's own scheme (D-26):

```
owncord-next://invite/<code>[?host=<host>[&fp=<sha256>]]
owncord-next://<code>[?host=<host>[&fp=<sha256>]]    bare code = invite
owncord-next://message/<channel>/<message>[?host=<host>]
owncord-next://channel/<channel>[?host=<host>]
```

- Whole link at most 2 KiB; ids positive `i64`, decimal, no sign, no leading
  zero; `code` 1-64 bytes of `[A-Za-z0-9_-]`; `host` percent-decoded, 1-300
  bytes of printable ASCII, checked again as a `ServerAddr` by the client.
  `fp` is a SHA-256 as 64 hex digits, with or without a colon between pairs; a
  malformed or repeated one, or one without `host`, counts as none (D-488).
  Other query keys are ignored; a repeated `host` or a fragment is refused;
  the scheme matches case-insensitively. `parse(format(x)) == x` is a
  property test.

What a link may do (DL-2): navigate or pre-fill, nothing else. A link
without `host` targets the active session; with `host`, the session whose
`ServerKey` equals the parsed address.

| Link | Signed in to that server | Not signed in to it |
| --- | --- | --- |
| `message`, `channel` | open the channel only if it is in that session's `ChannelTree`; jump to the message once the message list offers it; bring the window forward | bring the window forward; the newest such link waits up to 60 s and opens when that server's channel tree loads (a link that started the app); a channel missing from the loaded tree, or a link to a signed-in server other than the one shown, is refused (links never switch servers) |
| `invite` | bring the window forward; joining from a signed-in state asks first (parity item, needs a design pick) | pre-fill the connect screen (needs a `Navigator`/connect pre-fill API, added in the deep-link PR) |

Registration (`owncord-platform::scheme`), per user, at start when missing
or pointing at another binary:

- Windows: `HKCU\Software\Classes\owncord-next` with `URL Protocol` and
  `shell\open\command` = `"<exe>" -- "%1"`.
- Linux: `$XDG_DATA_HOME/applications/com.owncord.native.link.desktop` with
  `NoDisplay=true` (a name of its own, or it would hide the packaged entry,
  G-720), `MimeType=x-scheme-handler/owncord-next;`, `Exec=<exe> -- %u` (the AppImage
  path when running from one), then `xdg-mime default` run directly (no
  shell, OPN-2). The installed app writes none: its package's
  `com.owncord.native.desktop` has the scheme.
- `owncord://` is never touched (D-26). The uninstaller (phase 5) removes
  the scheme key, the `.desktop` file, the login entry (D-360) and the
  `AppUserModelId` key.

## 4. Tray (D-19, D-42)

- `owncord-desktop::tray::TrayModel`: items (Show/Hide, Status with its
  own menu, Mute, Deafen, Open Log Folder, Quit; D-495), tooltip with the
  unread count, words from the app's text table (`TrayText`). The app sums the unread mentions of signed-in
  servers into the tooltip; Linux applies an update on the runtime
  (`LinuxTray::update_later`, the newest state wins), Windows at once.
- Linux: `ksni` directly, spawned off the UI thread; its `watcher_online` /
  `watcher_offline` callbacks report whether a tray is live. Windows:
  `tray-icon` (`default-features = false`) created on the UI thread (GPUI's
  loop dispatches every thread message; `tray-icon` re-adds the icon on
  `TaskbarCreated`), with one process-wide event handler that forwards by
  tray id.
- Left click and Show/Hide (the current client's label) send
  `TrayCommand::Open`; Quit sends `Quit`. With a live tray, `Open` closes the
  main window when it is the active window (Show/Hide), else opens it or
  brings it forward. The icon is the current client's (`app/owncord-app/
  assets/README.md`). `TrayShown(bool)` reports the tray host coming and
  going.
- A window being opened counts as open, so a launch or click meanwhile does
  not open a second one.

Window and quit rules (D-42; parity with the current client's "minimize to
tray", default on):

- With a live tray, closing the main window closes the window and keeps the
  process, its sessions and the tray. GPUI 0.3 cannot hide a window on Linux
  or Windows (G-260), so the window is closed, not hidden; this also frees
  its GPU surfaces. Without a live tray, closing the last window quits.
- `Activate`, `Open`, a link and a notification click open a new main window
  over the same view models when none exists, else bring it forward.
- If the tray goes offline while no window is open, the app opens a window.
- A start at login with "Start minimised" on opens no window and signs in
  without one (D-361); a tray that is not there after 10 s opens it.
- `Quit::request` first tells the instance listener to answer `2`, drops the
  tray, and makes dispatch ignore every later event; then the shutdown of
  section 3.6 runs.

Raising the window: the primary cannot always take the foreground. Windows:
the secondary grants it (`AllowSetForegroundWindow`). Linux: the activation
token from the frame, or from a notification click, arrives as
`PlatformEvent::FocusToken` just before the event it belongs to and goes to
the patched GPUI (D-235); on Wayland without one, activation only asks for
attention (G-261).

## 5. Notifications (REN-8, D-31, D-40, D-723)

- **Policy** in `owncord-client::notify` (D-44): a port of the current
  client's rules (`features/notifications/notifications.ts`,
  `features/channels/wsHandlers.ts`, `wsMentionAlerts.ts`,
  `features/messaging/chatNotify.ts`), not a new design. Three live sources,
  never history, a resume's replayed frames or `ready`:
  1. **`chat_message`** (reaches only the focused channel, the thread slot
     and every DM, G-038). Popup with author and body; a click opens the
     message.
  2. **`channel_activity`** entries (every other readable channel). Skipped:
     the main pane's channel, unknown ids, DMs (their own `chat_message`
     arrives), a thread the reader does not follow (the server tells every
     reader of a forum about its posts), and a message id at or below the
     channel's unread watermark or the newest loaded row. The frame has no
     text, so the popup is a title only ("Ana in #general", or "New message
     in #general" when the author is not known); a click opens the message.
  3. **`mention_count` rises** on a channel that is not the main pane's and
     not a DM. A rise waits 3 s for an activity entry that carries a mention;
     each such entry answers one rise, before or after it. An unanswered rise
     alerts "You were mentioned in #general" with no body and opens the
     channel; not for a thread the reader still does not follow by then. A
     lowered total takes back pending rises. Off while "Suppress @everyone"
     is on (the total does not say which kind raised it).
  Core offers the three to an `AlertSink` (`SessionParams.alerts`, never
  blocks) as `LiveAlert`s from the reducer: every live message; activity
  entries newer than their channel's newest known message, judged entry by
  entry before the counters take them in; and a mention total that changed,
  with the total before it (none for the channel being read). Ids the
  counters do not track (followed threads) get the same treatment from
  `AlertMemory`, at most 1024 of them. A resume's replayed `chat_message` is told apart as the
  current client does (`ReplayGate`, from `isReplayedFrame`): within 5 s of
  a replaying `auth_ok`, a frame stamped before it in server-clock terms,
  with the skew sampled from the last live frame.
  A followed thread is judged and named by its parent ("#parent › thread")
  and a click on an activity entry opens the parent.

  Gates, in order:
  1. Ignored sender: a server row (call log, group event), the reader, or a
     blocked author.
  2. Mention: a direct mention (user or one of the reader's roles) or
     `@everyone`/`@here`. With "Suppress @everyone" on, an alert only
     `@everyone`/`@here` caused is dropped; a direct mention still passes.
  3. Viewing: the window is focused, the surface is open (the main pane's
     channel, the DM in the popup, or the open thread) and its loaded rows
     go up to the live tail (scrolled up still counts as viewing, a jump
     back in history does not). Viewing means no alert at all.
  4. Level and mute: the channel's level (server `notification_default`
     until per-channel levels exist) — "nothing" silences everything,
     "mentions" needs a mention, a DM passes every level; then the mute,
     which a mention passes.
  5. Plan: Do Not Disturb silences popup, flash and chime, a mention
     included. Focused on another surface: no popup and no flash, the chime
     may play; on a phone the popup shows then too. Then each preference gates its own signal (desktop
     notifications, flash taskbar, the sounds switch and the mention or
     message sound). A plan with nothing to do ends here.
  6. Coalescing: within 5 s of the last alert for the same channel, a new
     one is folded away (a burst is one alert); a mention is never folded
     and restarts the window.
  State (coalescing times, pending mention rises) is per session and dropped
  at teardown. The policy is pure: it takes the frame, a read-only view of
  the session (names, blocks, levels, mutes, preferences, status, panes) and
  the time, and returns an `Alert { popup, flash, chime }` (the popup is the built
  notice, the chime a mention's or a message's);
  pending rises come due through `poll(now)`, which the client calls from
  one timer. Until settings, blocks, threads and status exist in this
  client, the view answers with the current client's defaults (level from
  the server, no mutes, no blocks, every preference on, "Suppress
  @everyone" off, not Do Not Disturb). The flash and the chime are planned
  here and delivered when the window and audio lanes offer them.
  A message with any `kind`, an unknown one included, is a server row and
  never alerts, as in the current client.
- **App wiring** (`owncord-app::alerts`): the pump drains the shared
  `AlertQueue` right after each turn, so the view models already hold that
  turn's deltas. One policy per signed-in session is kept and dropped when
  its session ends (its pending rises go with it); one timer waits for the
  earliest due rise over all policies. The view answers only for the live
  session's channel tree and member list: a message on another signed-in
  server is titled with the channel fallback ("#Channel 7") and its activity
  entries do not alert; each of tree, member list and message window counts
  only while it holds that session. DMs and threads are not in the view
  models yet, so they are unknown places too, and the watermark is the
  newest loaded row until the unread pointer reaches the view models. Focus
  is read from the window when the shell opens and cleared when it closes
  (close-to-tray). Only the popup is delivered; flash and chime wait for
  their lanes.
- **Text** in `owncord-desktop::notify`, as the current client words it
  (`lib/notificationDelivery.ts`, `i18n/connect.ts`): plain text through
  `sanitize_plain`; title at most 80 characters and body at most 100, each
  cut with "..."; titles "{author} in {place}", "{author} mentioned you in
  {place}", "New message in {place}", "You were mentioned in {place}", where
  the place is `#channel`, `#parent › thread` or the DM's name (with the
  server name when more than one server is signed in); a webhook author is
  its name (at most 32 characters) marked BOT. The body is the message's
  visible words with a spoiler replaced by its label, or the attachment
  count for an attachment-only message. Streamer mode, read when the notice
  is shown, replaces title and body with "OwnCord" / "New message". UI
  words from the app's text table.
- **Tag**: one per (server key, channel); a new notice replaces the
  channel's previous one, so live notices are bounded by the channel count.
- **Target**: `NoticeTarget { session, server, channel, message }`. A click
  for a session that has ended is dropped (D-29).
- **Delivery**: `trait Notifier` (`owncord-desktop`), one adapter per OS in
  `owncord-platform`, on Linux and Windows with one worker and a bounded queue
  (`try_send`).
  GPUI's notification API is not used (D-40).
  - Linux (`notify_linux`): `zbus` to `org.freedesktop.Notifications` over
    one session-bus connection that both sends and listens (some servers
    deliver `ActionInvoked` only to the sending connection); `replaces_id`
    per tag; `ActionInvoked` and `NotificationClosed` on the same task;
    clicks remembered for the newest 256 notices; `GetCapabilities` once per
    connection, and `& < >` escaped when it lists `body-markup`;
    `desktop-entry` hint `com.owncord.native`.
  - Windows (`notify_windows`): one worker thread (WinRT calls pump
    messages and must not run on GPUI's thread). Toast XML built through
    `XmlDocument` (`SetInnerText`, `SetAttribute`), `activationType=
    "protocol"`, `launch` = the target's `owncord-next://` link, Tag and
    Group per notice tag so a new toast replaces the old one. A click opens
    the link through the registered handler whether or not the app still
    runs (section 2). The process sets
    `SetCurrentProcessExplicitAppUserModelID("com.owncord.native")` and
    registers `HKCU\Software\Classes\AppUserModelId\com.owncord.native` with
    the display name, both in `main` before any window or toast and in every
    build (an unpackaged app's toasts are dropped silently without the key).
  - iPhone (`notify/ios.rs`, D-723): `UNUserNotificationCenter`, whose calls
    return at once, so without a worker. The notice tag is the identifier, so
    a new notice replaces the old one; the target's link is kept in
    `userInfo`. The delegate is set on the main thread before GPUI runs:
    GPUI starts the app with its first scene, when the tap that started the
    app is already told. Leave to notify is asked
    once, after the first sign-in (`alerts/permission.rs`), and by the Allow
    button of the Notifications page.
- **Click-through**: Linux maps the clicked id to its `NoticeTarget` and
  offers `PlatformEvent::NotificationActivated`; Windows arrives as
  `PlatformEvent::OpenLink`; an iPhone gives the link of the notice back,
  which goes the same way. All end in the `message` link navigation of
  section 3 plus window activation.

## 6. Identity

App id `com.owncord.native` everywhere (section 13): the window's
`app_id` (Wayland), the `.desktop` file, the notification `desktop-entry`
hint, the AUMID, the instance names.

## 7. Ownership

| Thing | Owner | Ends when |
| --- | --- | --- |
| Instance lock | a process-lifetime holder created in `main` | process exit |
| Instance listener task + handlers (<= 4) | `InstanceServer` in an app global; handlers in its `JoinSet` | quit step 1 switches it to answering `2`; runtime shutdown ends it |
| `PlatformEvents` receiver | the app's dispatch task in `AppTasks` | app exit |
| Tray | an app global | dropped at quit step 1 |
| Notifier worker | the adapter (aborts or joins on drop) | client shutdown |
| Alert state (coalescing times, pending mention rises) | `owncord-client::notify`, per session | session teardown |

## 8. Tests (automated, no hand steps)

- Grammar: table tests from the current client's cases, `format`/`parse`
  property test, no-panic property; fuzz target with lane E's harness.
- Single instance (both OS in CI, spawned test binaries): the second launch
  forwards the link and exits; a stale socket file after a killed primary;
  oversize, truncated and wrong-version frames closed without a reply; reply
  `2` during shutdown makes the second launch become the primary; a peer
  check failure refuses (Linux via an injected credential check).
- Tray: Linux under `dbus-run-session` with a stub `StatusNotifierWatcher`:
  the item registers, `Activate` yields `Open`, the menu's Quit yields
  `Quit`, watcher loss is reported. Windows: creation on a thread that pumps
  messages, menu-event mapping.
- Notifications: Linux against a stub `org.freedesktop.Notifications` on a
  private bus: escaped body with `body-markup`, `replaces_id` reuse, an
  `ActionInvoked` maps to the right `NoticeTarget`. Windows: XML, `launch`
  and tag building, and the worker queue; no real toast on CI. Policy unit
  tests, one per gate and source: ignored senders, Suppress @everyone, viewing
  versus focused elsewhere, level and mute (a mention passes the mute, not
  "nothing"), Do Not Disturb, coalescing with the mention bypass, activity
  watermarks, and mention rises matched before and after their entry,
  withdrawn by a lowered total and alerted after 3 s.
  App test: `NotificationActivated` and `OpenLink` open the channel; a
  channel not in the tree does not navigate.
