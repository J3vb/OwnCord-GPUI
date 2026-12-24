//! One connection attempt: sign in, run until it ends, and say how it ended.

use super::socket::{auth_text, reader_task, since, writer_task};
use crate::error::TerminalReason;
use crate::session::{
    AttemptCtx, AttemptId, CseqTracker, Inbound, Live, Outbound, READER_QUEUE, RESTART_GRACE,
    SessionCommand, Socket, SubAction, Task, VoiceSignal, WRITER_QUEUE, bump, write,
};
use owncord_proto::PROTOCOL_EPOCH;
use owncord_proto::payloads::{Auth, Ping};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio::time::{Instant, Interval, MissedTickBehavior, sleep_until};

pub(in crate::session) enum AttemptEnd {
    /// The socket dropped or failed; `healthy` says how long it was
    /// authenticated.
    Dropped { healthy: Option<Duration> },
    /// `SERVER_BUSY` before `auth_ok`.
    Busy(Duration),
    /// A `cseq` gap or unreadable frame: redial now with `last_seq`.
    GapResume,
    /// `auth_ok` or `ready` did not decode: the connection is of no use.
    Unreadable,
    /// A terminal outcome.
    Terminal(TerminalReason),
    /// Teardown began: the writer is kept for the final frames.
    Stopped,
}

#[derive(PartialEq, Eq)]
pub(in crate::session) enum Phase {
    AwaitingAuth,
    Connected(Instant),
}

pub(in crate::session) fn healthy(ctx: &AttemptCtx) -> Option<Duration> {
    match ctx.phase {
        Phase::Connected(since) => Some(Instant::now().saturating_duration_since(since)),
        Phase::AwaitingAuth => None,
    }
}

/// Nothing was read since the last suspected wake.
fn wake_unanswered(ctx: &AttemptCtx) -> bool {
    ctx.wake_at
        .is_some_and(|at| ctx.last_rx.load(Ordering::Acquire) < since(ctx.base, at))
}

pub(in crate::session) fn interval(period: Duration) -> Interval {
    let mut i = tokio::time::interval_at(Instant::now() + period, period);
    i.set_missed_tick_behavior(MissedTickBehavior::Delay);
    i
}

impl Task {
    // ----- one attempt -----------------------------------------------------

    pub(in crate::session) async fn run_attempt(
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

    pub(in crate::session) fn drain_inbound(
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

    pub(in crate::session) fn silence_deadline(&self, ctx: &AttemptCtx) -> Instant {
        let last = ctx.base + Duration::from_millis(ctx.last_rx.load(Ordering::Acquire));
        let silence = last + self.cfg.silence;
        match ctx.wake_deadline {
            Some(d) if wake_unanswered(ctx) => silence.min(d),
            _ => silence,
        }
    }

    /// A suspected wake: ping now, shorten the deadline to 15 s (never
    /// extending that of an earlier wake without an answer yet), and mark the
    /// next dials `wake`.
    pub(in crate::session) fn wake(&mut self, live: &Live, ctx: &mut AttemptCtx) {
        let now = Instant::now();
        let d = now + self.cfg.wake_deadline;
        let earlier = ctx.wake_deadline.filter(|_| wake_unanswered(ctx));
        ctx.wake_deadline = Some(earlier.map_or(d, |old| old.min(d)));
        ctx.wake_at = Some(now);
        // What was read in this millisecond came before the ping.
        (ctx.last_rx).fetch_min(since(ctx.base, now).saturating_sub(1), Ordering::AcqRel);
        let _ = write(live, None, &Ping {});
        self.wake_next_dial = true;
    }

    /// Stops the attempt's tasks and joins them; requests pending on the
    /// attempt fail `Offline` (section 4.5).
    pub(in crate::session) async fn end_attempt(&mut self, mut live: Live) {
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
                sent: true,
                retry_after: None,
            });
        }
    }
}
