# 8. Performance architecture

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
  under memory pressure or when minimised). Beside it the broker keeps the
  files of other sites it fetched, 24 MB at most and a few minutes after their
  last use (D-562).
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
  measures, and fails above a CPU-side draw p99 of 8 ms on a PR (D-460), and
  nightly of twice what a fixed scene takes on the same machine (D-594).
