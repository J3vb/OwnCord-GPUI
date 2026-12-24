//! The session side of DM calls, voice moderation and voice channel
//! sessions: the frames reduced by `ring` and
//! `rooms`, and the commands the user starts.

use super::{LeaveOutcome, Live, Task, VoiceSignal, decode, write};
use crate::delta::DeltaKind;
use crate::rows::CallsView;
use crate::session::{ActionOutcome, CallAction, LiveAlert, Waits};
use crate::state::DomainState;
use owncord_proto::payloads::{
    CallDecline, CallDeclined, CallIncoming, CallRing, MAX_VOICE_STATUS_CHARS, UserStatus,
    VoiceChannelSession, VoiceJoin, VoiceModDeafen, VoiceModKick, VoiceModMove, VoiceModMute,
    VoiceRoomWarning, VoiceStatusSet,
};
use owncord_proto::{
    ChannelId, DecodeError, Envelope, RequestId, ServerMsgType, UserId, WsErrorCode,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::time::Instant;

mod ring;
mod rooms;
mod self_state;
mod signals_out;

pub use ring::{CallEvent, Calls, RING_SPACING, RING_WINDOW, Rooms};
pub use rooms::VoiceRooms;
pub use self_state::SelfState;

/// A ring held back until the server takes the next one.
#[derive(Debug)]
struct QueuedRing {
    at: Instant,
    request: RequestId,
    channel: ChannelId,
    reply: oneshot::Sender<ActionOutcome>,
}

/// What the session keeps about calls.
#[derive(Debug, Default)]
pub(super) struct CallDesk {
    calls: Calls,
    rooms: VoiceRooms,
    /// The view sent last.
    shown: CallsView,
    last_ring: Option<Instant>,
    queued: Option<QueuedRing>,
    self_frames: self_state::SelfFrames,
    pub(super) roster_due: Option<RosterDue>,
}

/// A join from its `voice_token` to its `voice_config`: who is in the channel
/// comes in between.
#[derive(Debug)]
pub(super) struct RosterDue {
    pub(super) channel: ChannelId,
    /// Until when it is no news who is there, except of those in `left`.
    pub(super) quiet_until: Instant,
    /// Who left the channel since the token.
    pub(super) left: BTreeSet<UserId>,
}

struct Roster<'a>(&'a DomainState);

impl Rooms for Roster<'_> {
    fn mine(&self) -> Option<ChannelId> {
        self.0.voice_channel_of(self.0.me()?.id)
    }
    fn others_in(&self, channel: ChannelId) -> bool {
        let me = self.0.me().map(|m| m.id);
        self.0.voice_users_in(channel).any(|u| Some(u) != me)
    }
}

/// Whether [`Task::dispatch_call_frame`] reduces `kind`.
pub(super) fn handles(kind: ServerMsgType) -> bool {
    matches!(
        kind,
        ServerMsgType::CallIncoming
            | ServerMsgType::CallDeclined
            | ServerMsgType::VoiceChannelSession
            | ServerMsgType::VoiceRoomWarning
    )
}

impl Task {
    /// Decodes and reduces one frame [`handles`] accepts.
    pub(super) fn dispatch_call_frame(
        &mut self,
        kind: ServerMsgType,
        env: &Envelope<'_>,
    ) -> Result<(), DecodeError> {
        match kind {
            ServerMsgType::CallIncoming => {
                let f: CallIncoming = decode(env)?;
                // The server holds these back in a DM of two, not in a group.
                if self.domain.is_blocked(f.from_user) {
                    return Ok(());
                }
                let events = self
                    .desk
                    .calls
                    .ring(&f, &Roster(&self.domain), Instant::now());
                self.calls_changed(Vec::new(), events);
            }
            ServerMsgType::CallDeclined => {
                let f: CallDeclined = decode(env)?;
                if let Some(me) = self.domain.me().map(|m| m.id) {
                    self.desk.calls.declined(f.channel_id, f.from_user, me);
                    self.calls_changed(Vec::new(), Vec::new());
                }
            }
            ServerMsgType::VoiceChannelSession => {
                let s: VoiceChannelSession = decode(env)?;
                if self.desk.rooms.apply(&s, self.domain.clock_offset_ms()) {
                    let d = vec![self.rooms_delta()];
                    self.emit(d);
                }
                let me = self.domain.me().map(|m| m.id);
                let mine = s.status_by.map(|by| Some(by) == me);
                self.actions.voice_status_shown(s.channel_id, mine);
            }
            ServerMsgType::VoiceRoomWarning => {
                let w: VoiceRoomWarning = decode(env)?;
                self.alert(LiveAlert::VoiceRoomWarning(w));
            }
            _ => {}
        }
        Ok(())
    }

    fn rooms_delta(&self) -> DeltaKind {
        DeltaKind::VoiceRoomsChanged {
            rooms: self.desk.rooms.list(),
        }
    }

    /// `ready` was applied: its voice channel sessions replace the set.
    pub(super) fn ready_rooms(&mut self, sessions: &[VoiceChannelSession]) {
        let offset = self.domain.clock_offset_ms();
        let d = self
            .desk
            .rooms
            .replace(sessions, offset)
            .then(|| self.rooms_delta());
        self.roster_moved(d.into_iter().collect());
    }

    /// The voice roster changed: sends it, and what follows from it for
    /// calls and voice channel sessions, as one group.
    pub(super) fn roster_changed(&mut self) {
        let d = vec![self.domain.voice_roster_changed()];
        self.roster_moved(d);
    }

    fn roster_moved(&mut self, mut d: Vec<DeltaKind>) {
        let domain = &self.domain;
        if self
            .desk
            .rooms
            .prune(|c| domain.voice_users_in(c).next().is_some())
        {
            d.push(self.rooms_delta());
        }
        let events = self.desk.calls.sync(&Roster(&self.domain), Instant::now());
        self.calls_changed(d, events);
        // Who left watches nothing any more.
        self.signal_watching();
    }

    fn calls_view(&self) -> CallsView {
        let mut view = self.desk.calls.view();
        view.dnd = self.presence.dnd();
        view
    }

    /// The calls and the voice channel sessions in full.
    pub(super) fn all_calls(&mut self) -> [DeltaKind; 2] {
        self.desk.shown = self.calls_view();
        let calls = Arc::new(self.desk.shown.clone());
        [DeltaKind::CallsChanged { calls }, self.rooms_delta()]
    }

    /// Emits `d` and the call state when it changed, then the events.
    pub(super) fn calls_changed(&mut self, mut d: Vec<DeltaKind>, events: Vec<CallEvent>) {
        let view = self.calls_view();
        if view != self.desk.shown {
            self.desk.shown = view.clone();
            d.push(DeltaKind::CallsChanged {
                calls: Arc::new(view),
            });
        }
        self.emit(d);
        for e in events {
            self.alert(LiveAlert::Call(e));
        }
    }

    /// Somebody wrote in `channel`.
    pub(super) fn call_message(&mut self, channel: ChannelId, author: UserId) {
        if self.domain.me().is_some_and(|me| me.id != author) {
            self.desk.calls.message_from_other(channel);
            self.calls_changed(Vec::new(), Vec::new());
        }
    }

    /// Sends `join`, or says that it could not go out.
    pub(super) fn join_call(&mut self, live: Option<&Live>, request: RequestId, join: &VoiceJoin) {
        // One the user did not ask for depends on where the server has them,
        // which `ready` tells first.
        let live = live.filter(|_| join.user_initiated || !self.marks_held);
        if live.is_some_and(|l| write(l, Some(request), join)) {
            self.outstanding_join = Some((request, join.channel_id));
            self.last_join = Some(request);
        } else {
            self.join_not_sent(request);
        }
    }

    /// The socket was down when the user joined a call.
    pub(super) fn join_not_sent(&mut self, request: RequestId) {
        self.voice(VoiceSignal::JoinFailed {
            request,
            code: None,
            sent: false,
            retry_after: None,
        });
    }

    /// The user leaves the call held here.
    pub(super) fn leave_call(&mut self, live: Option<&Live>, reply: oneshot::Sender<LeaveOutcome>) {
        self.call_left();
        self.queue_leave(live, Some(reply));
    }

    /// The user leaves their call.
    pub(super) fn call_left(&mut self) {
        self.desk.calls.hung_up();
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// The server took the call in `channel` (`None`: it did not say which)
    /// off this device.
    pub(super) fn call_taken(&mut self, channel: Option<ChannelId>) {
        self.desk.calls.taken(channel);
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// The DM is gone.
    pub(super) fn call_dm_closed(&mut self, channel: ChannelId) {
        self.desk.calls.forget(channel);
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// The next thing to do for calls: a ring window ends, or a held-back
    /// ring may go.
    pub(super) fn calls_due(&self) -> Option<Instant> {
        [
            self.desk.calls.next_deadline(),
            self.desk.queued.as_ref().map(|q| q.at),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Does what is due; `live` when connected.
    pub(super) fn calls_tick(&mut self, live: Option<&Live>) {
        let now = Instant::now();
        let events = self.desk.calls.expire(now);
        self.calls_changed(Vec::new(), events);
        // Nobody waits for it any more: the call was given up.
        if let Some(q) = self.desk.queued.take_if(|q| q.at <= now)
            && !q.reply.is_closed()
        {
            self.ring(live, q.request, q.channel, q.reply);
        }
    }

    /// The socket closed: a held-back ring is never sent later.
    pub(super) fn calls_disconnected(&mut self) {
        if let Some(q) = self.desk.queued.take() {
            let _ = q.reply.send(ActionOutcome::NotSent);
        }
    }

    /// The session ended for good: no call rings here any more, and none was
    /// missed.
    pub(super) fn calls_over(&mut self) {
        self.desk.calls = Calls::default();
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// The server refused a ring.
    pub(super) fn ring_refused(&mut self, channel: ChannelId, code: Option<WsErrorCode>) {
        self.desk.calls.ring_refused(channel, code);
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// Whether the user is in `channel` with nobody else.
    pub(super) fn alone_in(&self, channel: ChannelId) -> bool {
        let roster = Roster(&self.domain);
        roster.mine() == Some(channel) && !roster.others_in(channel)
    }

    /// Rings the others of the DM `channel`: now, or as soon as the server
    /// takes another ring. The user has to be in its voice channel, or the
    /// server refuses the ring.
    fn ring(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        channel: ChannelId,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let now = Instant::now();
        let here = Roster(&self.domain).mine() == Some(channel);
        let Some(live) = live.filter(|_| here && self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        if let Some(at) = self
            .desk
            .last_ring
            .map(|t| t + RING_SPACING)
            .filter(|at| *at > now)
        {
            let queued = QueuedRing {
                at,
                request,
                channel,
                reply,
            };
            if let Some(old) = self.desk.queued.replace(queued) {
                let _ = old.reply.send(ActionOutcome::NotSent);
            }
            return;
        }
        let frame = CallRing {
            channel_id: channel,
        };
        if !write(live, Some(request), &frame) {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        }
        self.desk.last_ring = Some(now);
        self.actions.add(request, Waits::Ring(channel), now, reply);
        // With somebody in the call already there is nothing to wait for:
        // the ring asks the rest of a group.
        if Roster(&self.domain).others_in(channel) {
            return;
        }
        let Some(dm) = self.domain.dm(channel) else {
            return;
        };
        let all: Vec<UserId> = dm.peers.iter().map(|p| p.id).collect();
        let online: Vec<UserId> = all
            .iter()
            .copied()
            .filter(|u| {
                self.domain
                    .members()
                    .presence(*u)
                    .is_none_or(|p| p.status != UserStatus::Offline)
            })
            .collect();
        // The server drops a ring to somebody offline, so waiting for them
        // would hold the ring after everyone else declined.
        let offline = !dm.is_group && online.is_empty();
        let callees = if online.is_empty() { all } else { online };
        self.desk.calls.rang(channel, callees, offline, now);
        self.calls_changed(Vec::new(), Vec::new());
    }

    /// What the user does about a call, or to somebody in voice.
    pub(super) fn call_act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        action: CallAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        match action {
            CallAction::Ring { channel } => {
                self.ring(live, request, channel, reply);
                return;
            }
            CallAction::Answered { channel } => {
                self.desk.calls.settle(channel);
                self.calls_changed(Vec::new(), Vec::new());
                let _ = reply.send(ActionOutcome::Done);
                return;
            }
            CallAction::Decline { channel } => {
                self.desk.calls.settle(channel);
                self.calls_changed(Vec::new(), Vec::new());
                let frame = CallDecline {
                    channel_id: channel,
                };
                // The server has no answer for it.
                let sent = live.is_some_and(|l| write(l, Some(request), &frame));
                let _ = reply.send(if sent {
                    ActionOutcome::Done
                } else {
                    ActionOutcome::NotSent
                });
                return;
            }
            _ => {}
        }
        let Some(live) = live.filter(|_| self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        let id = Some(request);
        let sent = match &action {
            CallAction::Mute {
                channel,
                user,
                muted,
            } => write(
                live,
                id,
                &VoiceModMute {
                    channel_id: *channel,
                    user_id: *user,
                    muted: *muted,
                },
            ),
            CallAction::Deafen {
                channel,
                user,
                deafened,
            } => write(
                live,
                id,
                &VoiceModDeafen {
                    channel_id: *channel,
                    user_id: *user,
                    deafened: *deafened,
                },
            ),
            CallAction::Move { user, to } => write(
                live,
                id,
                &VoiceModMove {
                    user_id: *user,
                    to_channel_id: *to,
                },
            ),
            CallAction::Disconnect { user } => write(live, id, &VoiceModKick { user_id: *user }),
            CallAction::Status { channel, status } => {
                status.chars().count() <= MAX_VOICE_STATUS_CHARS
                    && write(
                        live,
                        id,
                        &VoiceStatusSet {
                            channel_id: *channel,
                            status: status.clone(),
                        },
                    )
            }
            CallAction::Ring { .. } | CallAction::Decline { .. } | CallAction::Answered { .. } => {
                false
            }
        };
        if sent {
            self.actions
                .add(request, Waits::Call(action), Instant::now(), reply);
        } else {
            let _ = reply.send(ActionOutcome::NotSent);
        }
    }
}
