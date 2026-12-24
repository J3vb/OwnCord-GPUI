//! The connection attempts: dial, wait, run, end and drain, with the socket's
//! reader and writer tasks.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use owncord_proto::payloads::{Auth, MarkRead, Ping, VoiceLeaveRequest};
use owncord_proto::{ClientFrame, PROTOCOL_EPOCH};
use owncord_transport::{TransportError, WsEvent};
use secrecy::ExposeSecret;
use secrecy::zeroize::Zeroizing;
use tokio::sync::{Notify, Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Instant, Interval, MissedTickBehavior, sleep_until};
use tokio_util::sync::CancellationToken;

use super::{
    AUTH_FRAME_ROOM, AttemptCtx, AttemptEnd, AttemptId, ConnectionState, Inbound, LeaveOutcome,
    Live, MAX_BUSY_WAIT, MIN_BUSY_WAIT, Outbound, Phase, RESTART_GRACE, SessionCommand,
    SessionExit, Task, VoiceSignal, Wait, bump, new_request_id, write,
};
use crate::connection::{
    CseqTracker, FrameReader, FrameWriter, READER_QUEUE, READER_QUEUE_BYTES, Socket, WRITER_QUEUE,
};
use crate::error::TerminalReason;
use crate::subscriptions::SubAction;

pub(super) fn healthy(ctx: &AttemptCtx) -> Option<Duration> {
    match ctx.phase {
        Phase::Connected(since) => Some(Instant::now().saturating_duration_since(since)),
        Phase::AwaitingAuth => None,
    }
}

pub(super) fn interval(period: Duration) -> Interval {
    let mut i = tokio::time::interval_at(Instant::now() + period, period);
    i.set_missed_tick_behavior(MissedTickBehavior::Delay);
    i
}

/// The reader: always reads, so pings are answered and the server never
/// sees a stalled consumer (G-037). Never waits on the reducer: a full
/// queue ends the attempt deliberately.
pub(super) async fn reader_task(
    mut reader: Box<dyn FrameReader>,
    tx: mpsc::Sender<Inbound>,
    cancel: CancellationToken,
    base: Instant,
    last_rx: Arc<AtomicU64>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
) {
    let room = Arc::new(Semaphore::new(READER_QUEUE_BYTES));
    loop {
        // Cancel safety: `FrameReader::next` is cancel-safe by contract.
        let ev = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            ev = reader.next() => ev,
        };
        let ms = u64::try_from(Instant::now().saturating_duration_since(base).as_millis())
            .unwrap_or(u64::MAX);
        last_rx.store(ms, Ordering::Release);
        let (msg, last) = match ev {
            Ok(WsEvent::Text(t)) => {
                let size = u32::try_from(t.len()).unwrap_or(u32::MAX);
                let held = Arc::clone(&room).try_acquire_many_owned(size);
                (held.ok().map(|held| Inbound::Text(t, held)), false)
            }
            Ok(WsEvent::Activity) => (Some(Inbound::Activity), false),
            Ok(WsEvent::Closed { .. }) => (Some(Inbound::Closed), true),
            Err(_) => (Some(Inbound::Failed), true),
        };
        if msg.is_none_or(|msg| tx.try_send(msg).is_err()) {
            overflowed.store(true, Ordering::Release);
            overflow.notify_one();
            return;
        }
        if last {
            return;
        }
    }
}

/// The writer: drains its queue; a frame in flight is never cancelled (the
/// send is not a `select!` arm). Each write has the transport's 10 s
/// deadline.
pub(super) async fn writer_task(
    mut writer: Box<dyn FrameWriter>,
    mut rx: mpsc::Receiver<Outbound>,
    cancel: CancellationToken,
    failed: Arc<Notify>,
    leaves_unwritten: Arc<AtomicUsize>,
) {
    loop {
        // Cancel safety: only the receive is raced against cancellation.
        let msg = tokio::select! {
            biased;
            msg = rx.recv() => msg,
            () = cancel.cancelled() => return,
        };
        let result = match msg {
            Some(Outbound::Text(t)) => writer.send_text(t).await,
            Some(Outbound::Secret(mut t)) => writer.send_text(std::mem::take(&mut *t)).await,
            Some(Outbound::Leave { text, reply }) => {
                let r = writer.send_text(text).await;
                if r.is_ok() {
                    leaves_unwritten.fetch_sub(1, Ordering::AcqRel);
                    if let Some(reply) = reply {
                        let _ = reply.send(LeaveOutcome::Sent);
                    }
                }
                r
            }
            Some(Outbound::Ping) => writer.ping().await,
            Some(Outbound::Close) => {
                let _ = writer.close().await;
                return;
            }
            None => return,
        };
        if result.is_err() {
            failed.notify_one();
            return;
        }
    }
}

/// Joins every task of `set`; once `kill` fires the rest are aborted first.
pub(super) async fn join_all(set: &mut JoinSet<()>, kill: &CancellationToken) {
    let mut aborted = false;
    loop {
        // Cancel safety: `cancelled` and `JoinSet::join_next` are
        // cancel-safe.
        tokio::select! {
            biased;
            () = kill.cancelled(), if !aborted => {
                aborted = true;
                set.abort_all();
            }
            next = set.join_next() => {
                if next.is_none() {
                    return;
                }
            }
        }
    }
}

/// Serialises `auth` into one buffer sized up front, so no reallocation
/// leaves a copy of the token behind. The buffer is zeroized when dropped
/// unwritten; the writer moves it into the socket.
pub(super) fn auth_text(auth: &Auth) -> Option<Zeroizing<String>> {
    let room = AUTH_FRAME_ROOM
        + auth.token.expose_secret().len()
        + auth.identity_public_key.as_ref().map_or(0, String::len);
    let mut buf = Zeroizing::new(Vec::with_capacity(room));
    serde_json::to_writer(&mut *buf, &ClientFrame::new(None, auth)).ok()?;
    match String::from_utf8(std::mem::take(&mut *buf)) {
        Ok(text) => Some(Zeroizing::new(text)),
        Err(e) => {
            // Zeroized on drop.
            let _bytes = Zeroizing::new(e.into_bytes());
            None
        }
    }
}

impl Task {
    // ----- main loop -------------------------------------------------------

    pub(super) async fn run(mut self) -> SessionExit {
        self.show_warm_seed();
        // Panes set before the session started.
        let panes = *self.panes.borrow_and_update();
        self.apply_panes(panes, None);
        let mut wait = Wait::Now;
        loop {
            if self.terminal.is_some() || !self.wait_before_dial(wait).await {
                return self.drain(None).await;
            }
            if let Some((_, deadline)) = self.first_auth
                && Instant::now() >= deadline
            {
                self.terminate(TerminalReason::SignInTimedOut);
                return self.drain(None).await;
            }
            self.attempts = self.attempts.saturating_add(1);
            bump(&self.counters.attempts);
            let attempt = AttemptId(self.attempts);
            self.set_state(ConnectionState::Connecting { attempt });
            // Cancel safety: dropping the dial future closes the half-open
            // connection; nothing is lost.
            let connector = Arc::clone(&self.connector);
            self.cert_forgotten = false;
            let Some((dialled, redial)) = self.serve_dial(connector.connect()).await else {
                return self.drain(None).await;
            };
            let socket = match dialled {
                // Checked against what was trusted before: nothing goes out.
                Ok(_) if self.cert_forgotten => {
                    wait = Wait::Now;
                    continue;
                }
                Ok(s) => {
                    self.unreached = None;
                    s
                }
                Err(TransportError::PinRejected(pending)) => {
                    self.set_state(ConnectionState::Paused(pending));
                    if !self.wait_for_cert().await {
                        return self.drain(None).await;
                    }
                    wait = Wait::Now;
                    continue;
                }
                Err(TransportError::Busy { retry_after }) => {
                    // Full: everyone refused was told the same wait.
                    let spread = Duration::from_millis(self.rng.u64(0..=5_000));
                    let d = retry_after.clamp(MIN_BUSY_WAIT, MAX_BUSY_WAIT) + spread;
                    self.extend_first_auth(d);
                    wait = Wait::Busy(d);
                    continue;
                }
                Err(e) => {
                    self.unreached = e.unreached();
                    let d = self.backoff.fail(&mut self.rng);
                    // The network or the user came back while this dial
                    // ran: the next one does not wait.
                    wait = if redial { Wait::Now } else { Wait::For(d) };
                    continue;
                }
            };
            let (end, live) = self.run_attempt(attempt, socket).await;
            match end {
                AttemptEnd::Stopped => return self.drain(Some(live)).await,
                other => {
                    self.end_attempt(live).await;
                    // No frames arrive until the next attempt, and typing
                    // is not replayed: what is shown would never expire.
                    let d = self.domain.clear_typing();
                    self.emit(d);
                    wait = match other {
                        AttemptEnd::Terminal(r) => {
                            self.terminate(r);
                            Wait::Now
                        }
                        AttemptEnd::Busy(d) => Wait::Busy(d),
                        AttemptEnd::Unreadable => {
                            // Never a healthy connection: the wait grows.
                            self.unreadable = true;
                            Wait::Unreadable(self.backoff.fail(&mut self.rng))
                        }
                        AttemptEnd::GapResume => Wait::Now,
                        AttemptEnd::Dropped { healthy } => self.after_drop(healthy),
                        AttemptEnd::Stopped => Wait::Now,
                    };
                }
            }
        }
    }

    pub(super) fn terminate(&mut self, r: TerminalReason) {
        self.terminal = Some(r);
        self.set_state(ConnectionState::Terminal(r));
    }

    pub(super) fn after_drop(&mut self, healthy: Option<Duration>) -> Wait {
        if let Some(plan) = self.restart.take() {
            self.restart_recovery = true;
            let now = Instant::now();
            let at = if now > plan.drop_at {
                now + plan.offset
            } else {
                plan.drop_at + plan.offset
            };
            return Wait::Restart(at);
        }
        if healthy.is_some_and(|h| h >= self.cfg.healthy_reset) {
            self.backoff.reset();
        }
        Wait::For(self.backoff.fail(&mut self.rng))
    }

    /// Waits before a dial. Returns `false` when the session stops.
    pub(super) async fn wait_before_dial(&mut self, wait: Wait) -> bool {
        let (until, shortenable) = match wait {
            Wait::Now => return !self.stop.is_cancelled(),
            Wait::For(d) => {
                let until = Instant::now() + d;
                self.set_state(ConnectionState::Reconnecting {
                    failures: self.backoff.failures(),
                    retry_at: until.into_std(),
                    why: self.unreached,
                    can_retry_now: true,
                });
                (until, true)
            }
            Wait::Busy(d) => {
                self.set_state(ConnectionState::ServerBusy);
                (Instant::now() + d, false)
            }
            Wait::Unreadable(d) => {
                let until = Instant::now() + d;
                self.set_state(ConnectionState::Unreadable {
                    retry_at: until.into_std(),
                });
                (until, true)
            }
            Wait::Restart(at) => {
                self.set_state(ConnectionState::Reconnecting {
                    failures: self.backoff.failures(),
                    retry_at: at.into_std(),
                    why: None,
                    can_retry_now: false,
                });
                (at, false)
            }
        };
        loop {
            self.follow_age_gates(None);
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: every arm is cancel-safe (token, sleep,
            // mpsc/watch receive, `Sender::reserve`, which only loses its
            // place in the queue); sends happen in the arm bodies only.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return false,
                () = sleep_until(until) => return true,
                () = sleep_until(calls_at.unwrap_or(until)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) if shortenable => {
                        self.wake_next_dial = true;
                        return true;
                    }
                    Some(SessionCommand::Away(away)) => {
                        // Back at the PC: do not sit out the wait.
                        let back = self.user_away && !away;
                        self.handle_command(SessionCommand::Away(away), None);
                        if back && shortenable {
                            return true;
                        }
                    }
                    Some(c) => self.handle_command(c, None),
                    None => return false,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    /// Runs `dial` while commands, pane changes and answers are served as
    /// between dials: it may take as long as the connection limits allow.
    /// Returns its result and whether the network or the user came back
    /// meanwhile; `None` when the session is to stop.
    pub(super) async fn serve_dial<T>(
        &mut self,
        dial: impl Future<Output = T>,
    ) -> Option<(T, bool)> {
        tokio::pin!(dial);
        let mut redial = false;
        loop {
            self.follow_age_gates(None);
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: `dial` is pinned across turns; every other arm
            // is cancel-safe as in `wait_before_dial`.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return None,
                r = &mut dial => return Some((r, redial)),
                () = sleep_until(calls_at.unwrap_or_else(Instant::now)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) => redial = true,
                    Some(SessionCommand::Away(away)) => {
                        // Back at the PC, as in `wait_before_dial`.
                        redial |= self.user_away && !away;
                        self.handle_command(SessionCommand::Away(away), None);
                    }
                    Some(c) => self.handle_command(c, None),
                    None => return None,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    pub(super) async fn wait_for_cert(&mut self) -> bool {
        loop {
            self.follow_age_gates(None);
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: every arm is cancel-safe (token, sleep,
            // mpsc/watch receive, `Sender::reserve`, which only loses its
            // place in the queue); sends happen in the arm bodies only.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return false,
                () = sleep_until(calls_at.unwrap_or_else(Instant::now)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::ResumeAfterCert) => return true,
                    Some(c) => self.handle_command(c, None),
                    None => return false,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    // ----- one attempt -----------------------------------------------------

    pub(super) async fn run_attempt(
        &mut self,
        attempt: AttemptId,
        socket: Socket,
    ) -> (AttemptEnd, Live) {
        let (reader, writer) = socket;
        let cancel = self.root.child_token();
        let (in_tx, mut in_rx) = mpsc::channel::<Inbound>(READER_QUEUE);
        let (out_tx, out_rx) = mpsc::channel::<Outbound>(WRITER_QUEUE);
        let now = Instant::now();
        let mut ctx = AttemptCtx {
            phase: Phase::AwaitingAuth,
            cseq: CseqTracker::default(),
            base: now,
            last_rx: Arc::new(AtomicU64::new(0)),
            overflow: Arc::new(Notify::new()),
            overflowed: Arc::new(AtomicBool::new(false)),
            writer_failed: Arc::new(Notify::new()),
            auth_deadline: now + self.cfg.auth_reply,
            gap_at: None,
            wake_at: None,
            wake_deadline: None,
            last_tick: now,
            last_tick_wall: self.clock.now_ms(),
            expect_ready: false,
            source_unknown: false,
            asked_from: self.seq.last_seq(),
            replayed: false,
            voice_seqs: HashMap::new(),
            roster_due: None,
        };
        self.marks_held = true;
        let mut tasks = JoinSet::new();
        tasks.spawn(reader_task(
            reader,
            in_tx,
            cancel.clone(),
            ctx.base,
            Arc::clone(&ctx.last_rx),
            Arc::clone(&ctx.overflow),
            Arc::clone(&ctx.overflowed),
        ));
        tasks.spawn(writer_task(
            writer,
            out_rx,
            cancel.clone(),
            Arc::clone(&ctx.writer_failed),
            Arc::clone(&self.leaves_unwritten),
        ));
        let live = Live {
            id: attempt,
            out: out_tx,
            tasks,
            cancel,
        };

        // auth: last_seq is the applied watermark (D-30).
        let auth = Auth {
            token: self.token.clone(),
            last_seq: ctx.asked_from,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: self.subs.panes().main_channel,
            full_state: self.full_state_owed,
            wake: self.wake_next_dial,
            identity_public_key: self.identity_key.clone(),
            features: vec![Auth::FEATURE_VOICE_ROSTER],
        };
        if self.wake_next_dial {
            bump(&self.counters.wake_dials);
        }
        let queued =
            auth_text(&auth).is_some_and(|text| live.out.try_send(Outbound::Secret(text)).is_ok());
        drop(auth);
        if !queued {
            return (AttemptEnd::Dropped { healthy: None }, live);
        }

        let mut heartbeat = interval(self.cfg.heartbeat);
        let mut ws_ping = interval(self.cfg.ws_ping);
        let mut outbox_tick = interval(self.cfg.outbox_tick);
        let far = now + Duration::from_secs(365 * 24 * 3600);

        let end = loop {
            let silence_at = self.silence_deadline(&ctx);
            let auth_at = match ctx.phase {
                Phase::AwaitingAuth => {
                    let first = self.first_auth.map_or(far, |(_, d)| d);
                    Some(ctx.auth_deadline.min(first))
                }
                Phase::Connected(_) => None,
            };
            let connected = matches!(ctx.phase, Phase::Connected(_));
            let outbox_busy = !self.domain.outbox().is_empty();
            self.follow_age_gates(connected.then_some(&live));
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let typing_at = self.domain.next_typing_expiry();
            let action_at = (self.actions.next_deadline().into_iter())
                .chain(self.posts.next_deadline())
                .min();
            let mark_at = self.domain.next_mark_at().filter(|_| !self.marks_held);
            let calls_at = self.calls_due();
            let now = Instant::now();
            let presence_at = (self.presence.due_at(now).into_iter())
                .chain(self.presence.timer_at(now, self.wall_ms()))
                .min();
            let focus_at = self.thread_focus_at;
            let late_at = self.late_reads.iter().map(|(_, at)| *at).min();
            let restart_ends = self.restart.as_ref().map(|r| r.drop_at + RESTART_GRACE);
            let outbox_at = (connected && !self.outbox_waits_for_clock())
                .then(|| self.domain.outbox_due(Instant::now()))
                .flatten()
                .map(|(at, _)| at);
            let warm_at = self.warm_next.filter(|_| self.warm_sink.is_some());
            // Cancel safety of every arm: CancellationToken::cancelled,
            // Notify::notified, mpsc and watch receives, Interval::tick,
            // sleep_until and Sender::reserve (which only loses its place in
            // the queue) are all cancel-safe; a losing arm loses nothing.
            // No arm sends: frames go to the writer with try_send inside the
            // arm bodies, and deltas to the non-blocking sink.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => break AttemptEnd::Stopped,
                () = ctx.overflow.notified() => {
                    bump(&self.counters.reader_overflows);
                    // Apply what was read, in order; resume from the watermark.
                    if let Some(end) = self.drain_inbound(&mut in_rx, &live, &mut ctx) {
                        break end;
                    }
                    break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                }
                () = ctx.writer_failed.notified() => {
                    break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                }
                msg = in_rx.recv() => {
                    let Some(msg) = msg else {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    };
                    if let Some(end) = self.on_inbound(msg, &live, &mut ctx) {
                        break end;
                    }
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) => {
                        if connected {
                            self.wake(&live, &mut ctx);
                        }
                    }
                    Some(SessionCommand::CertForgotten) => break AttemptEnd::GapResume,
                    Some(c) => self.handle_command(c, connected.then_some(&live)),
                    None => break AttemptEnd::Stopped,
                },
                changed = self.panes.changed(), if self.panes_open => {
                    self.on_panes(changed, connected.then_some(&live));
                }
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, connected),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                () = sleep_until(action_at.unwrap_or(far)), if action_at.is_some() => {
                    let late = self.actions.expire(Instant::now());
                    self.posts.expire(Instant::now());
                    self.recheck_unanswered(late, true);
                }
                () = sleep_until(warm_at.unwrap_or(far)), if warm_at.is_some() => self.save_warm(),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
                _ = heartbeat.tick() => {
                    let now = Instant::now();
                    let wall = self.clock.now_ms();
                    let mono = now.saturating_duration_since(ctx.last_tick);
                    let wall_elapsed = Duration::from_millis(wall.saturating_sub(ctx.last_tick_wall));
                    ctx.last_tick = now;
                    ctx.last_tick_wall = wall;
                    let suspended = wall_elapsed.saturating_sub(mono) > self.cfg.wake_gap
                        || mono > self.cfg.wake_gap;
                    if connected && suspended {
                        self.wake(&live, &mut ctx);
                    } else if connected && !write(&live, None, &Ping {}) {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    }
                }
                _ = ws_ping.tick() => {
                    let _ = live.out.try_send(Outbound::Ping);
                }
                _ = outbox_tick.tick(), if outbox_busy => self.outbox_tick(),
                () = sleep_until(silence_at) => {
                    if Instant::now() >= self.silence_deadline(&ctx) {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    }
                }
                () = sleep_until(auth_at.unwrap_or(far)), if auth_at.is_some() => {
                    break AttemptEnd::Dropped { healthy: None };
                }
                // Queued `mark_read`s, at most one batch a second.
                () = sleep_until(mark_at.unwrap_or(far)), if mark_at.is_some() => {
                    self.send_marks(&live);
                }
                () = sleep_until(calls_at.unwrap_or(far)), if calls_at.is_some() => {
                    self.calls_tick(connected.then_some(&live));
                }
                // The viewer's waiting status change, once the budget allows.
                () = sleep_until(presence_at.unwrap_or(far)), if connected && presence_at.is_some() => {
                    self.flush_presence(&live);
                }
                // A `thread_focus` the server had no budget for.
                () = sleep_until(focus_at.unwrap_or(far)), if connected && focus_at.is_some() => {
                    let thread = self.subs.panes().thread;
                    self.sub_action(SubAction::FocusThread(thread), Some(&live));
                }
                () = sleep_until(late_at.unwrap_or(far)), if connected && late_at.is_some() => {
                    self.read_late();
                }
                // The announced drop did not come.
                () = sleep_until(restart_ends.unwrap_or(far)), if restart_ends.is_some() => {
                    if connected {
                        self.set_restart(None, &live);
                    } else {
                        self.restart = None;
                    }
                }
                // The next queued message, once its turn has come.
                () = sleep_until(outbox_at.unwrap_or(far)), if outbox_at.is_some() => {
                    self.flush_outbox(&live);
                }
                // Next typing expiry; `expire_typing` drops every typer due by now,
                // so a past deadline fires once and moves on.
                () = sleep_until(typing_at.unwrap_or(far)), if typing_at.is_some() => {
                    let d = self.domain.expire_typing(Instant::now());
                    self.emit(d);
                }
                () = sleep_until(ctx.gap_at.unwrap_or(far)), if ctx.gap_at.is_some() => {
                    // Apply what was already read before resuming.
                    if let Some(end) = self.drain_inbound(&mut in_rx, &live, &mut ctx) {
                        break end;
                    }
                    break AttemptEnd::GapResume;
                }
            }
        };
        // Frames read before a drop are valid: apply them before the next
        // auth is built (section 4.5 step 2). Not on teardown or terminal.
        if matches!(end, AttemptEnd::Dropped { .. })
            && let Some(e) = self.drain_inbound(&mut in_rx, &live, &mut ctx)
        {
            self.presence.connection_lost(Instant::now());
            self.calls_disconnected();
            return (e, live);
        }
        self.presence.connection_lost(Instant::now());
        self.calls_disconnected();
        (end, live)
    }

    pub(super) fn drain_inbound(
        &mut self,
        rx: &mut mpsc::Receiver<Inbound>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        while let Ok(msg) = rx.try_recv() {
            if let Some(end) = self.on_inbound(msg, live, ctx)
                && !matches!(end, AttemptEnd::Dropped { .. } | AttemptEnd::GapResume)
            {
                return Some(end);
            }
        }
        None
    }

    pub(super) fn silence_deadline(&self, ctx: &AttemptCtx) -> Instant {
        let last = ctx.base + Duration::from_millis(ctx.last_rx.load(Ordering::Acquire));
        let silence = last + self.cfg.silence;
        match (ctx.wake_at, ctx.wake_deadline) {
            (Some(at), Some(d)) if last <= at => silence.min(d),
            _ => silence,
        }
    }

    /// A suspected wake: ping now, shorten the deadline to 15 s (never
    /// extending one due sooner), and mark the next dials `wake`.
    pub(super) fn wake(&mut self, live: &Live, ctx: &mut AttemptCtx) {
        let now = Instant::now();
        let _ = write(live, None, &Ping {});
        let d = now + self.cfg.wake_deadline;
        ctx.wake_deadline = Some(ctx.wake_deadline.map_or(d, |old| old.min(d)));
        ctx.wake_at = Some(now);
        self.wake_next_dial = true;
    }

    /// Stops the attempt's tasks and joins them; requests pending on the
    /// attempt fail `Offline` (section 4.5).
    pub(super) async fn end_attempt(&mut self, mut live: Live) {
        live.cancel.cancel();
        drop(live.out);
        self.pings.clear();
        while live.tasks.join_next().await.is_some() {}
        self.domain.connection_lost();
        // Read again after the reconnect's revalidation.
        let lost = self.actions.connection_lost();
        self.posts.connection_lost();
        self.recheck_unanswered(lost, false);
        if let Some((request, _)) = self.outstanding_join.take() {
            self.voice(VoiceSignal::JoinFailed {
                request,
                code: None,
            });
        }
    }

    /// Teardown and terminal path: answers final commands until `Close`.
    /// When `kill` fires it stops waiting, aborts every task it owns and
    /// joins them.
    pub(super) async fn drain(mut self, live: Option<Live>) -> SessionExit {
        let mut live = live;
        let kill = self.kill.clone();
        while self.close_reply.is_none() {
            // Cancel safety: `cancelled` and `mpsc::Receiver::recv` are
            // cancel-safe.
            let cmd = tokio::select! {
                biased;
                () = kill.cancelled() => break,
                cmd = self.commands.recv() => cmd,
                // A view may still wait for a call that was already running.
                Some(done) = self.dm_rx.recv() => {
                    self.finish_dm(done);
                    continue;
                }
                Some(r) = self.act_rx.recv() => {
                    self.on_act_result(r);
                    continue;
                }
            };
            let Some(cmd) = cmd else {
                break;
            };
            match cmd {
                SessionCommand::VoiceLeave { reply } => {
                    self.queue_leave(live.as_ref(), Some(reply))
                }
                SessionCommand::Close { reply } => self.close_reply = Some(reply),
                // Ending: nothing reads DM results any more.
                SessionCommand::OpenDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::CloseDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::GroupDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::DmRequest { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::UpdateProfile { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::Note { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::Privacy { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::AgeConsent { reply, .. }
                | SessionCommand::ManageChannels { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                other => self.handle_command(other, None),
            }
        }
        if let Some(save) = self.final_warm_save() {
            // Cancel safety: dropping the save leaves the sink's write to
            // finish on its own.
            tokio::select! {
                biased;
                () = kill.cancelled() => {}
                _ = tokio::time::timeout(crate::warm::WARM_FINAL_SAVE, save) => {}
            }
        }
        if let Some(mut l) = live.take() {
            if !self.marks_held {
                for (channel_id, id) in self.domain.take_last_marks() {
                    write(
                        &l,
                        Some(new_request_id()),
                        &MarkRead {
                            channel_id,
                            message_id: Some(id),
                        },
                    );
                }
            }
            // Graceful close through the writer, then join both tasks. The
            // reader ends with the socket; the writer ends after the close
            // frame.
            let _ = l.out.try_send(Outbound::Close);
            drop(l.out);
            tokio::select! {
                biased;
                () = kill.cancelled() => {}
                _ = l.tasks.join_next() => {}
            }
            l.cancel.cancel();
            join_all(&mut l.tasks, &kill).await;
        }
        self.aux.abort_all();
        join_all(&mut self.aux, &kill).await;
        if self.terminal.is_none() {
            self.set_state(ConnectionState::Closed);
        }
        if let Some(r) = self.close_reply.take() {
            let _ = r.send(());
        }
        SessionExit {
            terminal: self.terminal,
            leave_owed: self.leave_owed || self.leaves_unwritten.load(Ordering::Acquire) > 0,
            aborted: kill.is_cancelled(),
        }
    }

    /// Queues `voice_leave` to the writer, or owes it when the socket is
    /// down. `reply` is answered `Sent` by the writer once the frame is
    /// written; dropped unanswered if it never is.
    pub(super) fn queue_leave(
        &mut self,
        live: Option<&Live>,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
    ) {
        let text = ClientFrame::new(None, &VoiceLeaveRequest {}).to_json().ok();
        let reply = match (live, text) {
            (Some(l), Some(text)) => {
                self.leaves_unwritten.fetch_add(1, Ordering::AcqRel);
                match l.out.try_send(Outbound::Leave { text, reply }) {
                    Ok(()) => return,
                    Err(e) => {
                        self.leaves_unwritten.fetch_sub(1, Ordering::AcqRel);
                        match e.into_inner() {
                            Outbound::Leave { reply, .. } => reply,
                            _ => None,
                        }
                    }
                }
            }
            _ => reply,
        };
        self.leave_owed = true;
        if let Some(r) = reply {
            let _ = r.send(LeaveOutcome::Owed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::MAX_WS_MESSAGE_BYTES;
    use secrecy::SecretString;

    /// A connection that only ever has large frames.
    struct Flood;

    impl FrameReader for Flood {
        fn next(&mut self) -> crate::connection::BoxFuture<'_, Result<WsEvent, TransportError>> {
            Box::pin(async { Ok(WsEvent::Text("x".repeat(MAX_WS_MESSAGE_BYTES))) })
        }
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
    )]
    async fn unread_frames_end_the_attempt_at_the_byte_budget() {
        let (tx, mut rx) = mpsc::channel(READER_QUEUE);
        let overflowed = Arc::new(AtomicBool::new(false));
        reader_task(
            Box::new(Flood),
            tx,
            CancellationToken::new(),
            Instant::now(),
            Arc::default(),
            Arc::default(),
            Arc::clone(&overflowed),
        )
        .await;
        assert!(overflowed.load(Ordering::Acquire));
        let mut queued = 0;
        while let Ok(Inbound::Text(text, _)) = rx.try_recv() {
            queued += text.len();
        }
        assert_eq!(queued, READER_QUEUE_BYTES);
    }

    #[test]
    fn the_auth_frame_is_serialised_without_reallocating() {
        let token = "t".repeat(3000);
        let auth = Auth {
            token: SecretString::from(token.clone()),
            last_seq: 7,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: None,
            full_state: false,
            wake: false,
            identity_public_key: None,
            features: vec![Auth::FEATURE_VOICE_ROSTER],
        };
        let room = AUTH_FRAME_ROOM + token.len();
        let text = auth_text(&auth).unwrap();
        assert_eq!(text.capacity(), room, "one buffer, never regrown");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["type"], "auth");
        assert_eq!(v["payload"]["token"], token);
    }
}
