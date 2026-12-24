//! The dial loop: what each attempt ends in, and the wait before the next one.

use crate::error::TerminalReason;
use crate::session::{
    AttemptEnd, AttemptId, ConnectionState, MAX_BUSY_WAIT, MIN_BUSY_WAIT, SessionCommand,
    SessionExit, Task, bump,
};
use owncord_transport::TransportError;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

pub(in crate::session) enum Wait {
    Now,
    For(Duration),
    /// A `server_restart` redial: a network-return signal does not shorten it.
    Restart(Instant),
    /// `SERVER_BUSY`: wait at least this long.
    Busy(Duration),
    /// The sign-in frames could not be read; may be cut short like `For`.
    Unreadable(Duration),
}

pub(in crate::session) struct RestartPlan {
    pub(in crate::session) drop_at: Instant,
    pub(in crate::session) offset: Duration,
    /// Whether the user is told.
    pub(in crate::session) shown: bool,
}

impl Task {
    // ----- main loop -------------------------------------------------------

    pub(in crate::session) async fn run(mut self) -> SessionExit {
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
                        AttemptEnd::Unreadable { healthy } => {
                            self.unreadable = true;
                            self.held(healthy);
                            Wait::Unreadable(self.backoff.fail(&mut self.rng))
                        }
                        AttemptEnd::GapResume => Wait::Now,
                        AttemptEnd::Dropped { healthy, .. } => self.after_drop(healthy),
                        AttemptEnd::Stopped => Wait::Now,
                    };
                }
            }
        }
    }

    pub(in crate::session) fn terminate(&mut self, r: TerminalReason) {
        self.terminal = Some(r);
        self.set_state(ConnectionState::Terminal(r));
    }

    pub(in crate::session) fn after_drop(&mut self, healthy: Option<Duration>) -> Wait {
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
        self.held(healthy);
        Wait::For(self.backoff.fail(&mut self.rng))
    }

    /// The connection was signed in for `healthy`: after a good while the
    /// waits start small again.
    fn held(&mut self, healthy: Option<Duration>) {
        if healthy.is_some_and(|h| h >= self.cfg.healthy_reset) {
            self.backoff.reset();
        }
    }

    /// Waits before a dial. Returns `false` when the session stops.
    pub(in crate::session) async fn wait_before_dial(&mut self, wait: Wait) -> bool {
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
    pub(in crate::session) async fn serve_dial<T>(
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

    pub(in crate::session) async fn wait_for_cert(&mut self) -> bool {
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
}
