# 4. State model

## 4.1 Shape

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

## 4.2 Identity, normalisation, derived data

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

## 4.3 Event application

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

## 4.4 The Delta contract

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

## 4.5 Connection, resume and liveness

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
   `capabilities.game_activity`, and decides for songs too on a server that has
   `capabilities.listening_activity`), snapshots replaced by diff (unchanged rows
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
  `wake`. The app also reports each sleep: after 60 s or more the session
  gives the connection up and dials at once (D-587).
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

## 4.6 Optimistic sends and the outbox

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

## 4.7 View models, navigation and visible panes

The main window layout is that of the current client (D-598, section 10.1). Navigation therefore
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
delta group to the ones it changes, which alone notify. Unread counters, typing
and threads of a server that is not on screen are kept without a notify (D-585).

Chatty signals live in their own small entities. Where one also holds quiet
state, the sidebar, the member list and the messages follow a `Revision` of
that state and not the entity: `ViewModels::audiences` says for each entity
what each of the three follows (D-565).

## 4.8 Subscriptions and freshness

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
  the live channel and thread are revalidated, as is a window never read or
  with a scroll anchor; the rest of the recent channel cache stays stale and
  is read on refocus. A DM window is revalidated when it has never been
  fetched (opened while offline) and after every full resync
  (`replay_source: none`), when nothing was replayed.
- A window off screen that is not a DM takes no new rows from others, live or
  replayed: messages before them may be missing. The unread counters count
  them, a row it holds still changes, and it is read on refocus.
- Reaction totals that a resume or a missing answer left uncertain are read
  again message by message. When a window has more than 16 of them, and more
  than it has pages, its pages are read instead, and tried again like a failed
  revalidation.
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

## 4.9 Multi-server profiles

- A profile is a `SavedServer` (`crates/owncord-client/src/profiles.rs`),
  stored as a `ProfileEntry`.
- Several `ServerSession`s are live at once, one per signed-in server, and one
  is shown (O-02, revised 2026-12-22, D-244; it holds only while B3 does).
  Switching servers signs nobody out. Servers that are not shown keep only
  channel tree, members, read state, unread counters and voice roster; no
  message bodies. One voice call at a time, whatever the server.
- Per (server, account): secrets, caches, outbox, settings overrides. Per
  server: TLS pins. Per peer: identity pins.
