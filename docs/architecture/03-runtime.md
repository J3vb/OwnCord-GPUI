# 3. Runtime and threading model

## 3.1 Threads

| Thread(s) | Runs | Rules |
| --- | --- | --- |
| GPUI main thread (foreground executor) | Input, layout, paint, entity updates, `cx.spawn` tasks | Never blocks; no `block_on`, no file or DNS I/O, no wire parsing, no markup parsing. |
| GPUI background executor | Small CPU jobs started from the UI (local fuzzy search) | `Send` futures only; never tokio I/O |
| tokio multi-thread runtime, `worker_threads = min(4, cores)`, `max_blocking_threads = 32`, named `oc-rt-*` | Network tasks, sessions, reducers, REST, image fetch, voice signalling and E2EE | Never touches a GPUI type |
| tokio blocking pool | file writer, keychain calls (with timeouts), image decode (semaphore: one per core, at most 4; 2 when the count is unknown) | Each use has a concurrency cap and a timeout |
| Video thread (one per process, `oc-video`) | I420 scale and convert for path B (section 9.6) | Never shares a lock with the UI |
| libwebrtc threads | Media encode/decode, network | Owned by the SDK |
| Audio callbacks (cpal) | Capture and playout | No locks shared with UI, no allocation, wait-free SPSC rings (`rtrb`), fixed-size buffers |

## 3.2 The bridge (`owncord-bridge`)

GPUI executors are not tokio; a tokio-reactor future polled on a GPUI executor
panics or never wakes (`docs/gotchas/`). The bridge is ours (no published
crate supports gpui 0.3) and is small and heavily tested.

- `Tokio::init(cx, slot)`: stores the `RuntimeSlot` in a GPUI `Global`. The
  runtime is built in `main` before GPUI starts.
  `Tokio::for_tests(cx)` (feature `test-support`) puts the test's own executor
  in its place.
- `spawn_tokio(cx, fut) -> gpui::Task<Result<T, Cancelled>>`: spawns on tokio,
  awaits the `JoinHandle` on the GPUI background executor, aborts the tokio
  task when the GPUI `Task` is dropped.
- `ask(cx, lost, call) -> gpui::Task<Result<T, E>>`: `spawn_tokio` for a call
  that answers with a `Result`; `lost` is the answer when none came because
  the runtime ended.
- `run(cx, work) -> gpui::Task<()>`: the same for work without an answer.
- `follow(rx, cx, each) -> gpui::Task<()>`: calls `each` on the foreground with
  the newest value after every change of a `watch` channel.
  `owncord_services::follow_settings` does it for a group of the settings and
  starts with the values now.
- `EventPump`: one per client. The tokio side writes into a coalescing
  `DeltaAccumulator` (section 4.4) and sets a wake flag; the foreground loop
  awaits the wake, swaps the accumulator out in O(1), applies it to entities
  and notifies only changed entities. The reducer never waits on the UI: the
  accumulator never blocks a producer. Per-turn work is capped (2 ms or 2,000
  deltas) and is split **only at source-event boundaries**, so a `ready` diff
  is never half-applied. Bursty sources are rate-floored to one apply per 8 ms.
- Pictures do not go through the bridge: each `VideoView` of
  `owncord-voice-api` holds the newest one until it is drawn (section 9.6).
- Commands go the other way as methods on `ClientHandle` that do a bounded
  `try_send` and return `Result<RequestId, Busy>` at once; the UI shows a busy
  state instead of queueing without bound.

## 3.3 Channels and backpressure

Every queue has a capacity, a full policy and a drop counter. No unbounded
queue for anything fed by the network, a device or a peer.

| Flow | Queue | Full policy |
| --- | --- | --- |
| WS reader -> session reducer (per attempt) | bounded 1024 frames and 96 MiB, `try_send` | Never wait: the attempt is ended deliberately and resumed from the applied watermark (section 4.5); counted |
| Session writer (per attempt) | bounded 256 | Caller gets `Busy`; each write has a 10 s timeout |
| Reducer -> UI | `DeltaAccumulator` (merge table, section 4.4) | Never blocks; per-window overflow becomes a `WindowSnapshot` delta carrying rows |
| UI -> client commands | bounded 256 | `Busy` to the caller |
| `VisiblePanes`, settings key groups | `tokio::sync::watch` | Latest value wins |
| Outbound chat sends | outbox (section 4.6) + ported rate limiter | Send disabled with cooldown |
| Core -> voice orchestration (`VoiceInbound`) and voice -> core (`VoiceOutput` frames) | bounded 256 each, ordered, lossless | On full: roster changes are rebuilt from a roster snapshot (`VoiceInboundEvent::Resync`); signals a roster cannot carry (token, ready, resumed, moved, disconnected, join failed) wait in order for room (up to 16); past that they are dropped and the resync says so (`lost`), and the orchestrator ends a held call the roster no longer lists (9.2) and gives up an outstanding join with `voice_leave`; never dropped silently |
| Audio capture -> encoder, decode -> playout | SPSC ring, <= 200 ms | Drop oldest back to prime |
| Video decode -> UI | one-slot mailbox per track subscription | Overwrite |
| Image fetch/decode | work queue 256 with cancellation by visibility epoch | Drop lowest priority |
| Logs | `tracing-appender` non-blocking, lossy | Drop with counter |

## 3.4 Cancellation and ownership

- Every long-lived task is owned: by a `JoinSet` inside the struct that
  started it, or by a GPUI `Task` stored in the entity that started it.
  Dropping the owner cancels the task. No detached `tokio::spawn` (review rule).
- Identities, from widest to narrowest:
  - `SessionId`: one per sign-in to a (server, account), a process-wide
    generation counter. Every `Delta`, request result and
    `VoiceOutput` carries it; the UI and the client router drop anything whose
    `SessionId` is not live.
  - `AttemptId`: one per connection attempt within a session. Terminal outcomes
    (`SESSION_REPLACED`, auth failure) count only when they arrive on the
    current attempt. The old attempt's reader and writer are joined before the
    next dial, so attempts never overlap.
  - `JoinAttempt`: one per voice join within a session (section 9.2).
- Each session owns a `CancellationToken` (child of the client token); each
  attempt owns a child token. Work from an older attempt or session checks its
  identity before writing shared state.
- `select!` arms are cancel-safe; a `send` of a frame or a delta is never a
  `select!` arm. No lock is held across `.await` (`clippy::await_holding_lock`
  denied).

## 3.5 Session teardown (sign-out, server switch, forget server)

Teardown is ordered and the first step is synchronous:

1. **Gate (synchronous).** Cancel the session token and close the session's
   routing gate in the client: from this instant nothing more flows from core
   to voice or to the UI for this `SessionId`, whatever tasks are still alive.
   The session leaves the registry, its profile's barrier is set and the
   teardown is counted as running in the same critical section, so no new
   session of the profile starts until the UI acknowledged step 5, and
   process shutdown always finds either the session or its teardown. Steps
   2-5 then run as a task of their own, so a caller that stops waiting never
   leaves the barrier without its delta.
2. **Voice (bounded 2 s).** If the call is held here, or a join was still
   outstanding, send `voice_leave` over the still-open socket, then leave the
   room and unpublish. If the socket is already down, or the frame is not
   written in time, set `leave_owed` for the profile (section 4.5) and leave
   the room locally. The client keeps it until it quits; a quit leaves the
   channel to the server's own grace window.
3. **Session (bounded 2 s).** Graceful WS close through the writer. Then abort
   and **join** every task of the session before continuing.
4. **Cache** (sign-out and forget only): delete caches, keychain entries and
   outbox for that (server, account), then call the logout endpoint
   (`POST /api/v1/auth/logout`, bounded 2 s) when signing out, so quitting
   during the call leaves no local data behind. A removal still waiting on
   the keychain after 1 s no longer holds the call back. Sign-out removes the token,
   remembered password and outbox key entries and the account's data and
   cache directories, and keeps the identity key, so a later sign-in keeps
   the voice identity others have pinned; forget removes the identity key
   too. The profile's barrier is still set, so a sign-in of the same profile
   waits for this step.
5. **Domain.** Drop state; emit a `SessionEnded { session_id }` barrier delta.
   A new session for the same (server, account) does not start until the UI
   pump has acknowledged this barrier.

Deadlines bound only the graceful parts; after a deadline the remaining tasks
are aborted and joined before the next step.

**Sign-in after a sign-out.** The sign-in flow saves the token and the
remembered password to the keychain only after `connect` returned `Ok` for
that profile, so a sign-out still in step 4 cannot remove the new entries.
While a sign-out of the same profile is still running, `connect` waits for
its barrier (5 s) and then returns `BarrierPending`; the UI shows "Signing
out" and tries again, up to six times in a row, then returns to the form.
A `connect` that fails for any other reason after the password (and code)
were accepted ends the sign-in: nothing stays pending and the form shows.

## 3.6 Process shutdown

1. Quit is requested (window close with quit, tray Quit, `SIGTERM` on Linux)
   through `owncord-bridge`'s `Quit::request`. The windows close at once and
   the watchdog (step 6) is armed.
2. A foreground task (not a blocking call) runs `ClientHandle::shutdown()`
   within one 3 s deadline: teardown steps 1-3 and 5 for every live session
   in parallel, and any teardown already running (a sign-out), cut at 2 s;
   outbox and drafts handed to the persist writer, then the voice engine
   closed and **joined** in the time left (LiveKit tasks and libwebrtc
   callbacks end before the runtime does). The engine is closed even when a
   teardown was cut at the deadline.
3. The persist writer receives its own `Stop` message (it is not a child of the
   root cancellation token), flushes, fsyncs and closes (1 s).
4. Root token fires; remaining tasks end.
5. The bridge takes the runtime out of the `Global` and calls
   `shutdown_timeout(500 ms)`; then GPUI quits (`App::quit`). GPUI gives its
   own `on_app_quit` handlers only 200 ms (G-131), so the sequence runs
   before `App::quit`, never inside that handler. When the platform quits
   first, the handler runs steps 2-5 itself (or waits for the sequence
   already running) and returns only when they finished: no window is left
   to draw, and the watchdog bounds the wait.
6. A watchdog thread started at step 1 calls `process::exit` after 5 s, so a
   stuck keychain prompt or device call can never leave an invisible process
   holding the single-instance lock. It is disarmed when step 5 ends, so the
   final drops and the log flush after GPUI returns are never cut.
7. Windows session end (`WM_ENDSESSION`) is not handled yet. When it is, its
   handler in `owncord-app` is the one place that may block the UI thread: it
   runs steps 2-3 with the same deadlines, because Windows ends the process
   when the handler returns.

Every file write is atomic, so a crash at any point leaves files consistent.
