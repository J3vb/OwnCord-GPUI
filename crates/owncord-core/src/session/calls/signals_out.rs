//! Voice signals to the orchestration task, parked while its queue is full.

use std::sync::Arc;

use owncord_proto::UserId;
use owncord_proto::payloads::{VoiceE2eeAnnounceIn, VoiceStateRow, VoiceWatching};
use tokio::sync::mpsc::error::TrySendError;

use crate::session::{Task, VOICE_PARKED, VoiceSignal, bump};

impl Task {
    /// Before `row` is applied: another user it moves out of a channel has
    /// left that one, which the call held there has to hear.
    pub(in crate::session) fn voice_left_behind(&mut self, row: &VoiceStateRow) {
        let user = row.user_id;
        if self.domain.me().is_some_and(|me| me.id == user) {
            return;
        }
        if let Some(channel) = self
            .domain
            .voice_channel_of(user)
            .filter(|channel| *channel != row.channel_id)
        {
            self.voice(VoiceSignal::Left { channel, user });
        }
    }

    /// A peer's announce: refused outside the server's limits, kept for a
    /// resync, and signalled only when kept (an announce from outside this
    /// user's channel reaches nobody).
    pub(in crate::session) fn voice_announce(&mut self, a: VoiceE2eeAnnounceIn) {
        if !a.within_limits() {
            bump(&self.counters.voice_frames_refused);
            return;
        }
        let a = Arc::new(a);
        if self.domain.apply_voice_announce(Arc::clone(&a)) {
            let a = self.domain.voice_announce_with_identity(&a);
            self.voice(VoiceSignal::Announce(a));
        }
    }

    /// Signals again each stored announce whose identity key, filled from
    /// its member, differs from `before` (the member's published key
    /// changed), so the engine verifies it with the key published now.
    pub(in crate::session) fn resignal_refilled(&mut self, before: &[(UserId, Option<String>)]) {
        for (user, fill) in self.domain.voice_identity_fills() {
            let changed = before.iter().any(|(u, old)| *u == user && *old != fill);
            if changed && let Some(a) = self.domain.voice_key_of(user) {
                self.voice(VoiceSignal::Announce(a));
            }
        }
    }

    /// Tells the orchestrator when somebody watches or hears something else.
    pub(in crate::session) fn signal_watching(&mut self) {
        let watching = self.domain.voice_watching();
        if watching != self.watching {
            self.watching = Arc::clone(&watching);
            self.voice(VoiceSignal::Watching(watching));
        }
    }

    /// Takes what a `voice_roster` says of who watches what.
    pub(in crate::session) fn watching_of_roster(&mut self, watching: Vec<VoiceWatching>) {
        if std::mem::take(&mut self.watching_anew) {
            self.domain.forget_voice_watching();
        }
        for w in watching {
            self.domain.apply_voice_watching(w);
        }
        self.signal_watching();
    }

    /// Tells the orchestrator when the server's video limit changed.
    pub(in crate::session) fn signal_video_cap(&mut self) {
        let cap = self.domain.server().policies().max_video_bitrate;
        if cap != self.video_cap {
            self.video_cap = cap;
            self.voice(VoiceSignal::VideoCap(cap));
        }
    }

    pub(in crate::session) fn signal_resumed(&mut self) {
        if let Some(me) = self.domain.me().map(|m| m.id) {
            let after_restart = std::mem::take(&mut self.restart_recovery);
            self.watching_anew = true;
            let away = self.away();
            self.voice(VoiceSignal::Resumed {
                me,
                after_restart,
                away,
            });
        }
    }

    /// Never waits. When the queue is full, a signal a roster can rebuild
    /// is dropped and a resync is owed, one worth nothing late
    /// ([`VoiceSignal::Speaking`]) is dropped; any other is parked and sent,
    /// in order, once there is room. Nothing overtakes a waiting signal.
    pub(in crate::session) fn voice(&mut self, sig: VoiceSignal) {
        if self.stop.is_cancelled() {
            return;
        }
        self.flush_voice();
        if self.voice_backlog() {
            self.park_voice(sig);
            return;
        }
        if let Err(TrySendError::Full(sig)) = self.voice_tx.try_send(sig) {
            self.park_voice(sig);
        }
    }

    pub(in crate::session) fn voice_backlog(&self) -> bool {
        self.voice_resync_owed || self.voice_resync_after || !self.voice_parked.is_empty()
    }

    pub(in crate::session) fn park_voice(&mut self, sig: VoiceSignal) {
        if sig.is_passing() {
            bump(&self.counters.voice_dropped);
            return;
        }
        if sig.rebuilt_by_resync() || self.voice_parked.len() >= VOICE_PARKED {
            bump(&self.counters.voice_dropped);
            let lost = !sig.rebuilt_by_resync();
            if self.voice_parked.is_empty() {
                self.voice_lost |= lost;
                self.voice_resync_owed = true;
            } else {
                self.voice_lost_after |= lost;
                self.voice_resync_after = true;
            }
        } else {
            self.voice_parked.push_back(sig);
        }
    }

    /// Sends the owed resync, then the parked signals, then the resync owed
    /// after them, while there is room.
    pub(in crate::session) fn flush_voice(&mut self) {
        if self.voice_tx.capacity() == 0 {
            return;
        }
        if self.voice_resync_owed {
            let roster = self.domain.voice_roster();
            let announces = self.domain.voice_keys();
            let watching = self.domain.voice_watching();
            let lost = self.voice_lost;
            match self.voice_tx.try_send(VoiceSignal::Resync {
                roster,
                announces,
                watching,
                lost,
            }) {
                Ok(()) => {
                    self.voice_resync_owed = false;
                    self.voice_lost = false;
                }
                Err(TrySendError::Full(_)) => return,
                Err(TrySendError::Closed(_)) => {
                    self.voice_resync_owed = false;
                    self.voice_lost = false;
                    self.voice_parked.clear();
                    self.voice_resync_after = false;
                    self.voice_lost_after = false;
                    return;
                }
            }
        }
        while let Some(sig) = self.voice_parked.pop_front() {
            match self.voice_tx.try_send(sig) {
                Ok(()) => {}
                Err(TrySendError::Full(sig)) => {
                    self.voice_parked.push_front(sig);
                    return;
                }
                Err(TrySendError::Closed(_)) => {
                    self.voice_parked.clear();
                    self.voice_resync_after = false;
                    self.voice_lost_after = false;
                    return;
                }
            }
        }
        if self.voice_resync_after {
            self.voice_resync_after = false;
            self.voice_resync_owed = true;
            self.voice_lost |= std::mem::take(&mut self.voice_lost_after);
            self.flush_voice();
        }
    }

    /// Owes a [`VoiceSignal::Resync`] (not lossy), after the parked signals
    /// when there are any, and sends what has room.
    pub(in crate::session) fn owe_voice_resync(&mut self) {
        if self.stop.is_cancelled() {
            return;
        }
        if self.voice_parked.is_empty() {
            self.voice_resync_owed = true;
        } else {
            self.voice_resync_after = true;
        }
        self.flush_voice();
    }

    /// The `reserve` arm found room in the voice queue.
    pub(in crate::session) fn on_voice_room<T>(&mut self, permit: T) {
        // The slot is released and taken again by the first waiting signal;
        // the session task is the queue's only sender.
        drop(permit);
        self.flush_voice();
    }
}
