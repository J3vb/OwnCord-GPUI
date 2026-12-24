# Session, client and bridge: concurrency notes

For concurrency review of step 1 (architecture sections 3, 4.4-4.8, 9.2).
Every task, queue and lock of `owncord-core`'s `ServerSession`,
`owncord-client`'s `Client` and `owncord-bridge` is listed here with its
owner and the ordering it guarantees. Update this file in the PR that
changes any of them.

## Tasks

| Task | Spawned by | Owner (dropping it cancels the task) | Ends when |
| --- | --- | --- | --- |
| Session task (`Task::run`) | `ServerSession::spawn` | `ServerSession` (`JoinHandle`, aborted on drop) | `finish` delivers `Close` after `begin_teardown` (waiting for room when the command queue is full); at the deadline `finish` fires the `kill` token and the task aborts and joins every task it owns, then ends (250 ms grace, then the task itself is aborted) |
| Reader (one per attempt) | session task | the attempt's `JoinSet` | socket ends, or the attempt token is cancelled |
| Writer (one per attempt) | session task | the attempt's `JoinSet` | its queue closes after a `Close` frame, a write fails, or the attempt token is cancelled |
| History fetches (one per window) | session task | `aux` `JoinSet`; the session keeps each window's `AbortHandle` and generation | page delivered or failed (a transport failure or a 5xx is tried again after 1, 2 and 4 s inside the task; a 4xx or an undecodable reply fails at once); aborted when a newer fetch of the window starts; aborted and joined in `drain` |
| History pages (at most one per window) | session task (`LoadOlder`, `LoadNewer`) | `aux` `JoinSet`; the session keeps each window's `AbortHandle` and page generation | page delivered or failed (one request, no retry); aborted when a revalidation of the window starts; aborted and joined in `drain` |
| DM calls (`OpenDm`, `CloseDm`) | session task | `aux` `JoinSet`, not tracked per DM | open: `POST /dms`, then `GET /dms`, the result goes back through the DM result queue and the session answers after applying the list; close: `DELETE /dms/{id}` answers the caller directly, the list changes when `dm_channel_close` arrives; aborted and joined in `drain` (a dropped reply reads as `NoSession`) |
| Warm-start saves (D-194) | session task, at most every 30 s once a `ready` arrived and only when the warm start changed | `aux` `JoinSet`, not tracked; the write itself runs on the blocking pool inside `WarmFile` | written or refused (a newer save already on disk, or the file closed by sign-out or forget); aborting the task does not stop a write already running, which is why sign-out closes the file before removing the account folders. The last save at the end runs in `drain`, after the final commands and before the socket closes, for up to 1 s or until `kill` |
| Voice router (one per session) | `ClientHandle::connect`, inside the registry critical section after `VoiceOrchestrator::register` | the registry entry (`JoinHandle`) | the session task drops its voice sender; joined in teardown step 3 (aborted after 2 s) |
| Engine-output router | `Client::start` | `Client` (`JoinHandle`, aborted on drop) | root token cancelled or the engine drops its sender |
| Engine retry | `Client::start` | `Client` (`JoinHandle`, aborted on drop) | root token cancelled; idle on a `Notify` until the orchestrator owes the engine something, then calls `VoiceOrchestrator::retry_owed` after 50 ms, doubling to 1 s, until nothing is owed |
| Teardown steps 2-5 (one per teardown) | `ClientHandle::teardown_by`, after step 1 ran synchronously | the runtime; the caller awaits its `JoinHandle`, and dropping the caller detaches it. A `Running` guard, created in the registry section that removes the session, counts it in `Inner::teardowns` | step 5 pushed `SessionEnded` (every step is bounded) |
| Teardown per session (shutdown only) | `ClientHandle::shutdown_within` | a local `JoinSet` | joined before the engine is closed; every bounded step is cut at the shared deadline minus the engine's share; teardowns already running are waited for (`Inner::teardowns` reaching 0, woken by `teardown_done`) until the same deadline |
| Quit sequence (steps 2-3, one per process) | `Quit::request`, or the `on_app_quit` fallback | the runtime (a plain `JoinHandle`: dropping the waiter does not abort it); the request's UI task waits for it through the background executor, the fallback through a `sync_channel(1)` | steps 2-3 returned their report (each bounded); then step 5 runs on the UI thread |
| Watchdog thread `oc-watchdog` | `Watchdog::arm`, from `Quit::request` before any step runs | `Watchdog` in the `Quit` global (armed until the process ends) | disarmed, or fires after 5 s |

Cancellation tokens: client root -> session `stop` (child) and client root
-> attempt token (child). The attempt token is not a child of `stop`, so
teardown can still write the final `voice_leave` and the close frame after
`stop` fired (G-122); the session cancels the attempt token itself in
`end_attempt` and after the close in `drain`. The old attempt's reader and
writer are joined before the next dial, so attempts never overlap. A
separate `kill` token per session (not a child of anything) is fired by
`finish` at its deadline: `drain` stops waiting for commands or the close
frame, aborts the attempt's tasks and the history fetches, and joins them.
`ClientHandle::shutdown_within` holds a drop guard on the root token, so
the root fires even if the shutdown future is dropped.

## Queues

| Queue | Capacity | Sender | Receiver | Full policy |
| --- | --- | --- | --- | --- |
| Session commands (`SessionCommand`) | 256 | `SessionHandle`, voice orchestrator | session task | `try_send`; the caller gets `Busy`. A voice join first reserves (`SessionHandle::reserve`) a place for every command it queues on the session, so `Busy` changes nothing. A `VoiceResync` that finds it full stays owed in the orchestrator and is asked again on its next event |
| Reader -> reducer (`Inbound`) | 1024 | reader | session task | `try_send`; on full the reader sets `overflowed` and wakes the session, which applies what was read and resumes from the applied watermark (counted) |
| Writer (`Outbound`) | 256 | session task | writer | `try_send`; a full queue counts as a failed write (outbox frames stay unwritten and are re-sent; pings drop). `voice_leave` is counted in `leaves_unwritten` (an `AtomicUsize` shared with the writer) until the writer wrote it; only then is its `LeaveOutcome::Sent` answered. A leave not written when the attempt ends is owed: re-sent after the next `auth_ok`, reported in `SessionExit::leave_owed`. The `auth` frame is serialised into one buffer sized up front and travels as a zeroizing string (`Outbound::Secret`) |
| History results | 64 | fetch tasks | session task | fetch task awaits (bounded by its own JoinSet size); stale tickets are ignored |
| DM open results | 64 | DM open tasks | session task | the task awaits (bounded by its own JoinSet size); a result is applied in arrival order |
| History pages | 64 | page tasks | session task | page task awaits (at most one per window); a ticket whose page generation the window no longer holds is ignored |
| Core -> client voice (`VoiceSignal`) | 256 | session task | voice router | `try_send`. On full, `State` and `Left` are dropped, counted, and a `Resync` with the full roster is owed; every other signal is parked (up to 16, in order; past that it is dropped and a resync owed with `lost: true`, on which the orchestrator ends a held call the roster no longer lists and gives up an outstanding join with `voice_leave`). Nothing overtakes a waiting signal: the resync goes first, then the parked signals, sent from the next signal or from a `Sender::reserve` arm in the session's `select!` loops that fires when room appears |
| Engine -> client (`VoiceOutput`) | `VOICE_QUEUE_CAPACITY` | engine | output router | engine awaits (lossless, never a `select!` arm) |
| `VisiblePanes` | `watch` | `ClientHandle::navigate` | every session | latest wins; once the sender is gone the session switches its `changed` arm off and keeps the last panes |
| Call ownership (`OwnershipMap`) | `watch` | voice orchestrator | UI, tests | latest decision wins: published after the state lock is released, with a generation number checked inside `send_if_modified` |
| Connection state | `watch` | session task | UI, tests | latest wins |
| Settings groups | `watch` per group | `SettingsStore` | consumers | latest wins |
| Send result | `oneshot` | session task | `SendTicket` | single value |
| Reducer -> UI | `SharedAccumulator` (merge table) | session task | `EventPump` | never blocks; per-window overflow becomes a `WindowSnapshot` |
| Fate of a message with files (`Delivery`) | 2 | session task | the message's task in `Uploads` | `try_send`, never full: after a `Lapsed` the next one needs a new release or is the end; dropped with the session |
| `Uploads` changes | `watch` | upload and message tasks | UI, message tasks | latest wins: a counter that says "look again" |
| Media-rate signals | `Mailbox` slot | engine side | foreground | overwrite |

## Locks

| Lock | Kind | Guards | Held for |
| --- | --- | --- | --- |
| `SharedAccumulator::inner` | `std::sync::Mutex` | pending groups, merge bookkeeping, ended and gated sessions | one push or one swap; `wake` runs after release |
| `VoiceOrchestrator::state` | `std::sync::Mutex` | sessions' call ownership, outstanding joins, pending leaves (`leave_unsent`), expected move rejoins (`server_left`), the held call, `JoinAttempt`, the resync owed for refused call signals (`resync`), directives the engine refused (`pending`), the ownership generation | one decision, including the non-blocking `engine.submit` and command `try_send`s it makes, so directives keep decision order. The device selection is read before it is taken; the ownership `watch` is written after it is released |
| `Inner::registry` | `std::sync::Mutex` | live sessions and unacknowledged `SessionEnded` barriers, one map each | check, insert, remove or look up; `connect` checks the profile and inserts in one section, teardown removes the session, sets the barrier and counts itself in `Inner::teardowns` in one section |
| `Mailbox::slots` | `std::sync::Mutex` | key -> slot map | create, remove or snapshot the map |
| Mailbox slot value | `std::sync::Mutex<Option<V>>` + `AtomicBool` dirty | one latest value | one store or one take |
| `Uploads::sessions` | `std::sync::Mutex` | per session: the files of drafts and of messages on their way | one change, including the `try_send` that tells the session about it, so a message is released once |
| `Watchdog` | `sync_channel(1)` | disarm signal | n/a |

No lock is held across `.await` (`clippy::await_holding_lock` is denied),
and no lock is taken while another is held, with one exception: `connect`
registers the session with the orchestrator and with `Uploads` inside the
registry section (order: registry, then either of the two; nothing takes them
the other way round). The orchestrator calls `SessionHandle::command`, which takes no
lock, and so does `Uploads`.

## Ordering guarantees

- **Frames in, deltas out.** One reader per attempt, one queue, one reducer:
  frames are applied in socket order. Each frame is one `DeltaGroup`; the
  accumulator merges but never splits or reorders groups, and the pump only
  stops a turn at a group boundary, so a `ready` diff is applied whole.
- **Revalidation.** One fetch per window: a newer one aborts the older
  task. When the pages cannot close the gap to the resident rows, rows up to
  the newest fetched id are replaced and newer rows (delivered live while
  the fetch ran) stay.
- **History pages.** A page starts only when neither end of the window is
  loading and no revalidation runs; a revalidation that starts while a page
  is in flight aborts it and moves the window's page generation on, so its
  result, if already queued, is dropped. Live messages for a detached window
  are held in id order and appended after the page that reattaches it.
- **Applied watermark.** `last_seq` moves only after a sequenced frame was
  applied. A frame read but not applied when the attempt ends is replayed by
  the next resume; frames read before a drop are applied before the next
  `auth` is built.
- **Seq epochs.** `replay_source: none` starts a new epoch: the watermark
  resets and the next `ready` is the baseline, so a lower server seq after a
  restart is applied, not dropped as a duplicate.
- **Post-`auth_ok` re-sends.** In order: owed `voice_leave` (owed while
  offline, or queued to the previous writer and never written), then focus
  (`channel_focus`, `thread_focus`), then the voice step (`Resumed`) for a
  buffer replay, then outbox re-sends (same `client_message_id`, once per
  socket, paced: what does not go out at once follows from the session
  loop's own timer). With a full resync the voice step follows `ready` (the roster
  comes with it), so it comes after the outbox re-sends; then stale windows
  are revalidated: after a replay every window but DMs plus DMs never
  fetched, after a full resync every window.
- **`full_state`.** Owed after an unreadable sequenced frame, a `cseq`
  gap or a second `ready`; cleared only by a `ready` that was read.
- **One `ready` a connection.** The server sends it once, right after
  `auth_ok`. A second one is not applied: the session connects again.
- **Voice.** Signals reach the orchestrator in core's order. A
  `voice_token` is accepted only for the outstanding join of the current
  `JoinAttempt`; every leave or move bumps the attempt, so a late event for
  an earlier join cannot act on the call. A stray token clears nothing; when
  the session has no outstanding join and holds no call, it is answered
  with `voice_leave`. Rejoins (after a `server_restart` drop, after
  `voice_moved` for a held call, a server-side leave, or an outstanding
  join such as a join-to-create hub's) are decided and sent under the state
  lock, with no `voice_leave`. Any join clears every session's expected
  move rejoin. A `voice_leave` that finds the command queue full stays
  pending and is queued before that session's next join, on its next
  signal, or at teardown (owed when it cannot be queued there). A join
  reserves room in the session's command queue for the held call's
  `voice_leave` (or a pending leave) and the `voice_join` before it ends
  the call or bumps the attempt; when the queue has no room it answers
  `Busy` and the call, the attempt and the outstanding join stay as they
  were. Call frames are queued under the state lock only for the held
  call, so each is ahead of that call's `voice_leave`; the session needs no
  separate call-held command to write them. A call signal the engine
  refuses is owed to the held call (`State::resync`, under the state lock)
  and asked of core as `SessionCommand::VoiceResync` (`try_send`; a full
  queue leaves it to the next core signal, engine output or accepted
  directive). Core owes the resync after any parked signals; the next
  `Resync` for the call settles it. A refused resync never asks again by
  itself (G-205); the engine retry task asks at a falling rate (G-207).
  Other directives the engine refuses are kept in `pending`, in order, and
  handed over first; `close_engine` sets `closed` under the lock before
  the engine's `close`, after which nothing is submitted.
- **Teardown.** Step 1 sets the profile's barrier and counts the teardown
  in `Inner::teardowns` as the session leaves the registry (one critical
  section, so shutdown always sees the session or its teardown), then
  closes both gates synchronously (accumulator: linearizable with pushes,
  only the `SessionEnded` barrier passes; orchestrator: signals of the
  session are dropped), before the first `.await`. Steps 2-5 run as
  their own task, so a dropped caller still reaches step 5. Steps 2-3 are
  bounded (2 s each, cut at the shutdown deadline when there is one) and
  every task is joined, also past a deadline. Step 4 (sign-out, forget)
  removes keychain entries and account directories (blocking pool), then
  makes the logout call (2 s). Step 5 pushes the barrier delta last; a new
  session of the same profile starts only after the UI acknowledged it, so
  it never overlaps step 4.
- **Sign-in.** The sign-in flow saves the token and the remembered
  password to the keychain only after `connect` returned `Ok` for that
  profile, so a sign-out of the profile still in step 4 cannot remove the
  new entries. While such a sign-out runs, `connect` waits for the barrier
  (`ClientTimings::barrier`, 5 s) and then returns `BarrierPending`; the UI
  shows "Signing out" and tries again, up to `MAX_SIGN_OUT_WAITS` (6) times
  in a row, then abandons the pending sign-in and shows the form.
- **Mailbox.** Producer: store, then set dirty, wake on a clear-to-set
  change. Consumer: clear dirty, then take. The last value of a burst is
  always delivered (loom model in `app/owncord-bridge/src/mailbox.rs`).
- **Shutdown.** `Quit::request` closes the windows and arms the watchdog,
  then the steps run in order on the runtime. The client step gets one 3 s
  budget: teardowns cut at 2 s (a sign-out already running is waited for
  until then), then the voice engine closed in the rest, then the root
  token; the bridge abandons it only as a backstop 250 ms later. Then the
  persist stop (1 s); then, back on the UI thread, the runtime's
  `shutdown_timeout(500 ms)`, and only then `App::quit`. GPUI's
  `on_app_quit` handler (200 ms, G-131) is only the fallback for a quit
  the platform started: it runs or joins the same sequence and waits for
  it before returning. The watchdog exits the process after 5 s.

## `select!` cancel safety

Every `select!` documents its arms in place. All arms are
`CancellationToken::cancelled`, `Notify::notified`, `mpsc`/`watch`
receives, `Interval::tick`, `sleep_until`, `JoinSet::join_next` or
`Sender::reserve` (which only loses its place in the queue), which lose
nothing when another arm wins. No arm sends: frames go to the writer with `try_send` inside arm
bodies and deltas to the non-blocking sink. `FrameReader::next` is
cancel-safe by contract (the WebSocket reader updates its closed flag only
after an item was taken).
