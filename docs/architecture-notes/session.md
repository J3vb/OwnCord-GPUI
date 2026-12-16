# Session, client and bridge: concurrency notes

For concurrency review of step 1 (architecture sections 3, 4.4-4.8, 9.2).
Every task, queue and lock of `owncord-core`'s `ServerSession`,
`owncord-client`'s `Client` and `owncord-bridge` is listed here with its
owner and the ordering it guarantees. Update this file in the PR that
changes any of them.

## Tasks

| Task | Spawned by | Owner (dropping it cancels the task) | Ends when |
| --- | --- | --- | --- |
| Session task (`Task::run`) | `ServerSession::spawn` | `ServerSession` (`JoinHandle`, aborted on drop) | `finish` sends `Close` after `begin_teardown`; aborted and joined at the deadline |
| Reader (one per attempt) | session task | the attempt's `JoinSet` | socket ends, or the attempt token is cancelled |
| Writer (one per attempt) | session task | the attempt's `JoinSet` | its queue closes after a `Close` frame, a write fails, or the attempt token is cancelled |
| History fetches | session task | `aux` `JoinSet` | page delivered; aborted and joined in `drain` |
| Voice router (one per session) | `ClientHandle::connect` | the registry entry (`JoinHandle`) | the session task drops its voice sender; joined in teardown step 3 (aborted after 2 s) |
| Engine-output router | `Client::start` | `Client` (`JoinHandle`, aborted on drop) | root token cancelled or the engine drops its sender |
| Teardown per session (shutdown only) | `ClientHandle::shutdown` | a local `JoinSet` | joined before the engine is closed |
| Watchdog thread `oc-watchdog` | `Watchdog::arm` | `Watchdog` (joined on disarm or drop) | disarmed, or fires after 5 s |

Cancellation tokens: client root -> session `stop` (child) and client root
-> attempt token (child). The attempt token is not a child of `stop`, so
teardown can still write the final `voice_leave` and the close frame after
`stop` fired (G-122); the session cancels the attempt token itself in
`end_attempt` and after the close in `drain`. The old attempt's reader and
writer are joined before the next dial, so attempts never overlap.

## Queues

| Queue | Capacity | Sender | Receiver | Full policy |
| --- | --- | --- | --- | --- |
| Session commands (`SessionCommand`) | 256 | `SessionHandle`, voice orchestrator | session task | `try_send`; the caller gets `Busy` |
| Reader -> reducer (`Inbound`) | 1024 | reader | session task | `try_send`; on full the reader sets `overflowed` and wakes the session, which applies what was read and resumes from the applied watermark (counted) |
| Writer (`Outbound`) | 256 | session task | writer | `try_send`; a full queue counts as a failed write (outbox frames stay unwritten and are re-sent; pings drop) |
| History results | 64 | fetch tasks | session task | fetch task awaits (bounded by its own JoinSet size); stale tickets are ignored |
| Core -> client voice (`VoiceSignal`) | 256 | session task | voice router | `try_send`; on full the signal is dropped, counted, and a `Resync` with the full roster is sent before the next signal |
| Engine -> client (`VoiceOutput`) | `VOICE_QUEUE_CAPACITY` | engine | output router | engine awaits (lossless, never a `select!` arm) |
| `VisiblePanes` | `watch` | `ClientHandle::navigate` | every session | latest wins |
| Connection state | `watch` | session task | UI, tests | latest wins |
| Settings groups | `watch` per group | `SettingsStore` | consumers | latest wins |
| Send result | `oneshot` | session task | `SendTicket` | single value |
| Reducer -> UI | `SharedAccumulator` (merge table) | session task | `EventPump` | never blocks; per-window overflow becomes a `WindowSnapshot` |
| Media-rate signals | `Mailbox` slot | engine side | foreground | overwrite |

## Locks

| Lock | Kind | Guards | Held for |
| --- | --- | --- | --- |
| `SharedAccumulator::inner` | `std::sync::Mutex` | pending groups, merge bookkeeping, ended and gated sessions | one push or one swap; `wake` runs after release |
| `VoiceOrchestrator::state` | `std::sync::Mutex` | sessions' call ownership, outstanding joins, the held call, `JoinAttempt` | one decision, including the non-blocking `engine.submit` and command `try_send`s it makes, so directives keep decision order |
| `Inner::sessions`, `Inner::barriers` | `std::sync::Mutex` | session registry, unacknowledged `SessionEnded` barriers | insert, remove or look up |
| `Mailbox::slots` | `std::sync::Mutex` | key -> slot map | create, remove or snapshot the map |
| Mailbox slot value | `std::sync::Mutex<Option<V>>` + `AtomicBool` dirty | one latest value | one store or one take |
| `Watchdog` | `sync_channel(1)` | disarm signal | n/a |

No lock is held across `.await` (`clippy::await_holding_lock` is denied),
and no lock is taken while another is held, except that the orchestrator
calls `SessionHandle::command`, which takes no lock.

## Ordering guarantees

- **Frames in, deltas out.** One reader per attempt, one queue, one reducer:
  frames are applied in socket order. Each frame is one `DeltaGroup`; the
  accumulator merges but never splits or reorders groups, and the pump only
  stops a turn at a group boundary, so a `ready` diff is applied whole.
- **Applied watermark.** `last_seq` moves only after a sequenced frame was
  applied. A frame read but not applied when the attempt ends is replayed by
  the next resume; frames read before a drop are applied before the next
  `auth` is built.
- **Seq epochs.** `replay_source: none` starts a new epoch: the watermark
  resets and the next `ready` is the baseline, so a lower server seq after a
  restart is applied, not dropped as a duplicate.
- **Post-`auth_ok` re-sends.** In order: owed `voice_leave`, then focus
  (`channel_focus`, `thread_focus`), then the voice step (`Resumed`) for a
  buffer replay, then outbox re-sends (same `client_message_id`, once per
  socket). With a full resync the voice step follows `ready` (the roster
  comes with it), so it comes after the outbox re-sends; then stale windows
  are revalidated.
- **Voice.** Signals reach the orchestrator in core's order. A
  `voice_token` is accepted only for the outstanding join of the current
  `JoinAttempt`; every leave or move bumps the attempt, so a late event for
  an earlier join cannot act on the call.
- **Teardown.** Step 1 closes both gates synchronously (accumulator:
  linearizable with pushes, only the `SessionEnded` barrier passes;
  orchestrator: signals of the session are dropped). Steps 2-3 are bounded
  (2 s each) and every task is joined before step 4 pushes the barrier. A new
  session of the same profile starts only after the UI acknowledged it.
- **Mailbox.** Producer: store, then set dirty, wake on a clear-to-set
  change. Consumer: clear dirty, then take. The last value of a burst is
  always delivered (loom model in `app/owncord-bridge/src/mailbox.rs`).
- **Shutdown.** Client teardown (2 s), then the persist stop (1 s), each
  abandoned at its deadline; then the runtime's `shutdown_timeout(500 ms)`;
  the watchdog exits the process after 5 s.

## `select!` cancel safety

Every `select!` documents its arms in place. All arms are
`CancellationToken::cancelled`, `Notify::notified`, `mpsc`/`watch`
receives, `Interval::tick` or `sleep_until`, which lose nothing when another
arm wins. No arm sends: frames go to the writer with `try_send` inside arm
bodies and deltas to the non-blocking sink. `FrameReader::next` is
cancel-safe by contract (the WebSocket reader updates its closed flag only
after an item was taken).
