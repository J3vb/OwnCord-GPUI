//! Rows whose reaction totals are uncertain are read again (D-161): one by
//! one when there are few, with their window's pages when there are many, as
//! after a resume that replays the reactions of a busy channel.

use owncord_proto::MessageId;

use super::Task;
use crate::delta::WindowKey;

/// More uncertain rows than this in one window are read with its pages.
const MAX_ROW_READS: usize = 16;

impl Task {
    /// Another user's replayed reaction to `id`. A hidden channel is read
    /// when it is opened, so its rows wait for that.
    pub(super) fn recheck_replayed(&mut self, w: WindowKey, id: MessageId) {
        if self.subs.is_live(w) || self.domain.is_dm(w) {
            self.domain.queue_recheck(w, id);
            self.start_rechecks();
        }
    }

    /// Reads again the rows a landed page or an action left uncertain.
    pub(in crate::session) fn start_rechecks(&mut self) {
        self.recheck_rows(false);
    }

    /// [`Self::start_rechecks`]. A window with many such rows is read as a
    /// whole when `whole`, and in the first seconds of a resume: never
    /// otherwise, so reads and reactions cannot chase each other for long.
    pub(in crate::session) fn recheck_rows(&mut self, whole: bool) {
        if whole || self.replay.resuming(self.clock.now_ms()) {
            let reading = &self.rechecking;
            let running = |w| reading.iter().filter(|(k, _)| *k == w).count();
            for w in self.domain.take_many_rechecks(MAX_ROW_READS, running) {
                // The pages bring these rows too.
                self.rechecking.retain(|(k, _)| *k != w);
                self.fetch(w, true);
            }
        }
        for t in self.domain.take_rechecks() {
            self.recheck(t);
        }
    }
}
