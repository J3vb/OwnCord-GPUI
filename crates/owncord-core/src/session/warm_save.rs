//! The session side of the warm start (D-194): the seed is shown before the
//! first dial, a fresh warm start goes to the sink at most every
//! [`WARM_SAVE_EVERY`] once a `ready` arrived ([`WARM_COUNTERS_EVERY`] when
//! only counters moved), and once more at the end.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::time::Instant;

use super::Task;
use crate::api::BoxFuture;
use crate::warm::{WARM_COUNTERS_EVERY, WARM_SAVE_EVERY, WarmStart};

impl Task {
    /// Shows the seed, once, before anything else of the session.
    pub(super) fn show_warm_seed(&mut self) {
        let Some(seed) = self.warm_seed.take() else {
            return;
        };
        self.last_main = seed.last_channel;
        let d = self.domain.seed_warm(&seed);
        self.emit(d);
        self.warm_saved = Some((seed, Instant::now()));
    }

    /// The warm start of now, when it differs from the last one shown or
    /// saved; it then counts as saved. `at_end`: the counters do not wait.
    fn changed_warm(&mut self, at_end: bool) -> Option<WarmStart> {
        self.warm_sink.as_ref()?;
        self.warm_next?;
        // The next start opens on no question.
        let last = self.last_main.filter(|c| !self.domain.age_gated(*c));
        let mut now = self.domain.warm_start(last);
        now.idle_chosen = self.presence.idle_chosen();
        now.status_timer = self.presence.timer();
        now.status_told = self.presence.told(Instant::now());
        let failed = self.warm_failed.swap(false, Ordering::AcqRel);
        let kept = self.warm_saved.as_ref().is_some_and(|(saved, at)| {
            let waits = !at_end && at.elapsed() < WARM_COUNTERS_EVERY;
            *saved == now || (waits && now.differs_in_counters_alone(saved))
        });
        if kept && !failed {
            return None;
        }
        self.warm_saved = Some((now.clone(), Instant::now()));
        Some(now)
    }

    /// The timer: hands a changed warm start to the sink without waiting.
    pub(super) fn save_warm(&mut self) {
        self.warm_next = Some(Instant::now() + WARM_SAVE_EVERY);
        // A finished task keeps its memory until it is taken out, and in a
        // quiet session nothing else does that.
        while self.aux.try_join_next().is_some() {}
        let Some(warm) = self.changed_warm(false) else {
            return;
        };
        if let Some(sink) = &self.warm_sink {
            let save = sink.save(warm);
            let failed = Arc::clone(&self.warm_failed);
            self.aux.spawn(async move {
                if !save.await {
                    failed.store(true, Ordering::Release);
                }
            });
        }
    }

    /// The save at the end of the session, when there is a change since a
    /// `ready`.
    pub(super) fn final_warm_save(&mut self) -> Option<BoxFuture<'static, bool>> {
        let warm = self.changed_warm(true)?;
        self.warm_sink.as_ref().map(|sink| sink.save(warm))
    }
}
