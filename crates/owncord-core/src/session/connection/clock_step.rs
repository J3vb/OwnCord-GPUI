//! This device's clock set right (or wrong) while connected. What it differs
//! from the server's is learned from `ready` alone, so without this every
//! message id made afterwards would be off by as much, and the server takes
//! none from the future.

use std::time::Duration;

use tokio::time::Instant;

use crate::session::{AttemptCtx, Task, random_bytes};

/// A smaller step does no harm, and the server drops a device that slept for
/// this long.
const STEP_MS: i64 = 60_000;

impl Task {
    /// `mono` passed since the last heartbeat, and `wall_ms` on the device's
    /// clock. A sleep can look like a step; the answer to the next ping tells
    /// them apart, for after a sleep there is none on this connection.
    pub(in crate::session) fn note_clock(ctx: &mut AttemptCtx, mono: Duration, wall_ms: i64) {
        let mono = i64::try_from(mono.as_millis()).unwrap_or(i64::MAX);
        let step = wall_ms.saturating_sub(mono);
        if step.saturating_abs() > STEP_MS {
            ctx.clock_step = ctx.clock_step.saturating_add(step);
        }
    }

    /// `ready` told the server's time: a step from before it is in the
    /// difference already.
    pub(in crate::session) fn clock_measured(&self, ctx: &mut AttemptCtx) {
        ctx.last_tick = Instant::now();
        ctx.last_tick_wall = self.clock.now_ms();
        ctx.clock_step = 0;
    }

    /// The server answered: the clock did step, and the difference with it.
    pub(in crate::session) fn follow_clock_step(&mut self, ctx: &mut AttemptCtx) {
        let step = std::mem::take(&mut ctx.clock_step);
        if step == 0 {
            return;
        }
        tracing::info!(step_ms = step, "this device's clock was set");
        let offset = self.domain.clock_offset_ms().saturating_sub(step);
        self.domain.set_clock_offset(offset);
        self.replay.server_offset(offset);
        let now = self.server_now_ms();
        let new = (self.domain.outbox_mut()).remint_refused(now, random_bytes);
        self.show_reminted(new);
    }
}
