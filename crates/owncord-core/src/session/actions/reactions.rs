//! The frames of reactions, and the reads that may already show what one says.

use crate::delta::WindowKey;
use crate::session::Task;
use owncord_proto::MessageId;
use owncord_proto::payloads::ReactionUpdate;
use std::time::Duration;
use tokio::time::Instant;

/// The frame of a reaction that a read already showed comes at most this
/// much later.
const FRAME_BEHIND_READ: Duration = Duration::from_secs(2);

impl Task {
    pub(in crate::session) fn on_reaction_update(&mut self, r: &ReactionUpdate) {
        let Some(action) = r.action else {
            // A change only a newer server knows: read the row's totals.
            self.domain
                .queue_recheck(WindowKey(r.channel_id), r.message_id);
            return self.start_rechecks();
        };
        let d = self.domain.apply_reaction_update(r);
        self.emit(d);
        if self.domain.me().is_some_and(|me| me.id == r.user_id) {
            self.actions.reacted(r.message_id, &r.emoji, action);
        } else if self.replay.resuming(self.clock.now_ms()) || self.just_read(r) {
            // The change may already be in a page read during the gap, or
            // just before its frame: the row's totals are read again.
            self.domain
                .queue_recheck(WindowKey(r.channel_id), r.message_id);
            self.start_rechecks();
        }
    }

    /// `window`, or one `message` of it, was read just now.
    pub(in crate::session) fn note_landed(
        &mut self,
        window: WindowKey,
        message: Option<MessageId>,
    ) {
        let now = Instant::now();
        self.landed
            .retain(|(_, _, at)| now.saturating_duration_since(*at) < FRAME_BEHIND_READ);
        self.landed.push((window, message, now));
    }

    fn just_read(&self, r: &ReactionUpdate) -> bool {
        let now = Instant::now();
        self.landed.iter().any(|(w, m, at)| {
            *w == WindowKey(r.channel_id)
                && m.is_none_or(|m| m == r.message_id)
                && now.saturating_duration_since(*at) < FRAME_BEHIND_READ
        })
    }
}
