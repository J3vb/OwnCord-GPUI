//! When the server was last heard, and so how long it was away.

use std::time::Duration;

use crate::session::{AttemptCtx, Task};

impl Task {
    /// Notes when the server was last heard. Not before this attempt told the
    /// orchestrator that it is back, which counts the absence from here; nor
    /// just after the PC slept, when a frame can still be from before that.
    pub(in crate::session) fn note_heard(&mut self, ctx: &AttemptCtx) {
        let now = self.clock.now_ms();
        let since_tick = Duration::from_millis(now.saturating_sub(ctx.last_tick_wall));
        let awake = since_tick <= self.cfg.heartbeat + self.cfg.wake_gap
            && (ctx.wake_at).is_none_or(|at| at.elapsed() >= self.cfg.wake_deadline);
        if awake && !self.marks_held {
            self.heard_ms = Some(now);
        }
    }

    /// How long the server was not heard, time asleep included.
    pub(in crate::session) fn away(&self) -> Duration {
        self.heard_ms.map_or(Duration::ZERO, |heard| {
            Duration::from_millis(self.clock.now_ms().saturating_sub(heard))
        })
    }
}
