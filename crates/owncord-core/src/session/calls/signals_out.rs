//! Voice signals to the orchestration task, parked while its queue is full.

use std::collections::BTreeSet;
use std::sync::Arc;

use owncord_proto::payloads::{
    VoiceE2eeAnnounceIn, VoiceRosterFrame, VoiceStateRow, VoiceTokenFrame, VoiceWatching,
};
use owncord_proto::{ChannelId, RequestId, UserId};
use tokio::sync::mpsc::error::TrySendError;
use tokio::time::Instant;

use super::RosterDue;
use crate::session::{ROSTER_WAIT, Task, VOICE_PARKED, VoiceSignal, bump};

fn place(row: &VoiceStateRow) -> (UserId, ChannelId) {
    (row.user_id, row.channel_id)
}

impl Task {
    /// The server let the user into a channel, asked for as `request`.
    pub(in crate::session) fn voice_token(
        &mut self,
        t: VoiceTokenFrame,
        request: Option<RequestId>,
    ) {
        let mut quiet_until = Instant::now();
        if self
            .outstanding_join
            .is_some_and(|(r, c)| Some(r) == request || c == t.channel_id)
        {
            self.outstanding_join = None;
            quiet_until += ROSTER_WAIT;
        }
        self.desk.roster_due = Some(RosterDue {
            channel: t.channel_id,
            quiet_until,
            left: BTreeSet::new(),
        });
        self.voice(VoiceSignal::Token {
            channel: t.channel_id,
            request,
            url: t.url,
            direct_url: t.direct_url.filter(|u| !u.is_empty()),
            token: t.token,
            key_holder: t.is_key_holder,
        });
    }

    /// A `voice_state`: what the roster and the call make of it.
    pub(in crate::session) fn voice_state(&mut self, row: VoiceStateRow) {
        if self.domain.apply_voice_state(&row) {
            self.roster_changed();
        }
        self.actions.voice_state_shown(&row);
        self.voice(VoiceSignal::State(row));
    }

    /// `voice_roster`: states, then keys, then watch sets (protocol.md). The
    /// server lists who is in a channel only between the token and the
    /// configuration of a join; any other list of states is not read. After
    /// a resume it sends the keys and the watch sets alone.
    pub(in crate::session) fn voice_roster(&mut self, r: VoiceRosterFrame) {
        let now = Instant::now();
        let mut changed = false;
        for s in r.states {
            let due = (self.desk.roster_due.as_ref())
                .filter(|due| [r.channel_id, s.channel_id] == [due.channel; 2]);
            let Some(due) = due else {
                bump(&self.counters.voice_frames_refused);
                continue;
            };
            changed |= if now < due.quiet_until && !due.left.contains(&s.user_id) {
                self.domain.list_voice_state(&s)
            } else {
                self.domain.apply_voice_state(&s)
            };
            self.voice(VoiceSignal::State(s));
        }
        if changed {
            self.roster_changed();
        }
        for a in r.keys {
            self.voice_announce(a);
        }
        self.watching_of_roster(r.watching);
    }

    /// Runs after every frame: signals each way in which a changed roster
    /// differs from what the signals so far said. A call hears of everyone
    /// who comes or goes, whatever kind of frame it was that changed it.
    pub(in crate::session) fn signal_roster(&mut self) {
        if !self.domain.take_voice_edited() {
            return;
        }
        let gone: Vec<(UserId, ChannelId)> = (self.voice_told.iter())
            .filter(|(user, _)| self.domain.voice_channel_of(**user).is_none())
            .map(|(user, channel)| (*user, *channel))
            .collect();
        for (user, channel) in gone {
            self.voice(VoiceSignal::Left { channel, user });
        }
        let came: Vec<VoiceStateRow> = (self.domain.voice_rows())
            .filter(|row| self.voice_told.get(&row.user_id) != Some(&row.channel_id))
            .cloned()
            .collect();
        for row in came {
            self.voice(VoiceSignal::State(row));
        }
    }

    /// Notes who is in which channel once `sig` was heard. Another user it
    /// moves out of a channel has left that one, which the call held there
    /// has to hear first.
    fn note_told(&mut self, sig: &VoiceSignal) {
        match sig {
            VoiceSignal::State(row) => {
                let (user, now) = place(row);
                let old = self.voice_told.insert(user, now);
                if let Some(channel) = old.filter(|old| *old != now)
                    && self.domain.me().is_none_or(|me| me.id != user)
                {
                    self.note_left(channel, user);
                    self.pass_voice(VoiceSignal::Left { channel, user });
                }
            }
            VoiceSignal::Left { channel, user } => {
                self.note_left(*channel, *user);
                if self.voice_told.get(user) == Some(channel) {
                    self.voice_told.remove(user);
                }
            }
            VoiceSignal::Ready { roster, .. } => {
                self.voice_told = roster.iter().map(place).collect();
            }
            _ => {}
        }
    }

    /// Whoever left the channel a join waits to hear about is news when it
    /// lists them after that.
    fn note_left(&mut self, channel: ChannelId, user: UserId) {
        if let Some(due) = self.desk.roster_due.as_mut()
            && due.channel == channel
            && Instant::now() < due.quiet_until
        {
            due.left.insert(user);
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

    /// Tells the orchestrator when what the server says of video changed.
    pub(in crate::session) fn signal_video_rules(&mut self) {
        let policies = self.domain.server().policies();
        let (cap, repair) = (policies.max_video_bitrate, policies.video_fec);
        if (cap, repair) != self.video_rules {
            self.video_rules = (cap, repair);
            self.voice(VoiceSignal::VideoRules { cap, repair });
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
        self.note_told(&sig);
        self.pass_voice(sig);
    }

    fn pass_voice(&mut self, sig: VoiceSignal) {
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
            let told = roster.iter().map(place).collect();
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
                    self.voice_told = told;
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
