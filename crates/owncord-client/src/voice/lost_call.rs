//! The call the server let go while this client was away, until it is back.
//!
//! | State | Kept in | Ends when |
//! |---|---|---|
//! | lost | `State::held`, with `State::lost` | [`LOST_SETTLE`] is over, or the connection is back without the call: joined again |
//! | waiting to try | `State::lost_call`, [`Next::At`] | that time is there, or the connection is back: joined again |
//! | joining | `State::lost_call`, [`Next::Answer`], and the session's `outstanding` | the token comes: held; it fails in a way that passes: waiting to try |
//! | listed | `State::lost_call`, [`Next::Left`] | the `voice_leave` of an earlier join comes: joined again; none does: given up |
//! | given up | nothing: `State::lost_call` is `None` | |
//!
//! *Listed*: the server has the user in the channel. That is from a join that
//! got no answer and was left, or from another device: a join now would take
//! the call off that one.
//!
//! Each of them is given up at once when the user leaves or joins
//! a call, on any server, when the server says why the call ended or moves
//! the user, when the account is in a call on another device, when a refusal
//! will not pass, and with its session. While it waits it is also given up
//! [`REJOIN_WITHIN`] after the call was lost, counted from when the server
//! was last heard.
//!
//! There is no held call while there is a `State::lost_call`, and every other
//! join and every call that is granted takes its place. A token or refusal
//! that comes later answers no join any more, so it changes nothing here.

use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::ConnectionState;
use owncord_core::connection::jitter;
use owncord_proto::payloads::CallEnd;
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_voice_api::{CallOwnership, CameraState, DisconnectReason, VoiceError, VoiceOwner};
use tokio::time::Instant;

use super::cut_switch::{CUT_WITHIN, CutSwitch};
use super::join_refused::Failure;
use super::{
    CallStatus, JoinWhy, LOST_SETTLE, Outstanding, REJOIN_WITHIN, REPLAY_WINDOW, Resumes, State,
    VoiceNotice, VoiceOrchestrator,
};

/// The wait after the first join of a lost call that failed, doubled with
/// each one up to [`RETRY_MOST`].
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MOST: Duration = Duration::from_secs(30);
/// How long the `voice_leave` of a join that was left may take.
const LEFT_WITHIN: Duration = Duration::from_secs(5);

/// What a lost call waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// The time of the next join.
    At(Instant),
    /// The answer to the join that is out.
    Answer,
    /// The `voice_leave` of an earlier join, until then.
    Left(Instant),
}

/// A call that was held here and is joined again.
#[derive(Debug, Clone, Copy)]
pub(super) struct LostCall {
    session: SessionId,
    pub(super) channel: ChannelId,
    next: Next,
    /// Given up then, unless a join is out.
    until: Instant,
    /// Joins that failed since the connection was last back.
    failed: u32,
}

impl LostCall {
    /// When something is to be done about it.
    pub(super) fn due(&self) -> Option<Instant> {
        match self.next {
            Next::At(at) => Some(at.min(self.until)),
            Next::Left(at) => Some(at),
            Next::Answer => None,
        }
    }

    /// What the UI shows of it.
    pub(super) fn status(&self, resumes: Resumes) -> CallStatus {
        CallStatus::Joining {
            session: self.session,
            channel: self.channel,
            moved: false,
            resumes,
        }
    }

    /// Tries again after a while, and not before `least`.
    fn wait(&mut self, least: Duration) {
        let wait = RETRY_FIRST * (1 << self.failed.min(4));
        let wait = wait.min(RETRY_MOST).max(least);
        self.failed += 1;
        // After a restart everybody is on the way back.
        let wait = jitter(&mut fastrand::Rng::new(), wait, wait + wait / 4);
        self.next = Next::At(Instant::now() + wait);
    }
}

/// Whether a join refused with `code` may go through later; `None` is no
/// answer.
fn passes(code: Option<WsErrorCode>) -> bool {
    matches!(
        code,
        // The last is the call itself, which is left first.
        None | Some(
            WsErrorCode::VoiceError
                | WsErrorCode::Internal
                | WsErrorCode::RequestTimeout
                | WsErrorCode::RateLimited
                | WsErrorCode::AlreadyJoined
        )
    )
}

impl State {
    /// The lost call of `session`.
    pub(super) fn lost_call_of(&mut self, session: SessionId) -> Option<&mut LostCall> {
        self.lost_call.as_mut().filter(|l| l.session == session)
    }

    /// Gives up the lost call of `session`, with the join that is out for it:
    /// the server may have made that one already. Returns whether there was a
    /// lost call.
    pub(super) fn forget_lost_call(&mut self, session: SessionId) -> bool {
        if self.lost_call_of(session).is_none() {
            return false;
        }
        self.lost_call = None;
        self.videos.joining(false);
        self.sounds.joining(false);
        if let Some(s) = self.sessions.get_mut(&session)
            && (s.outstanding.take_if(|o| o.why == JoinWhy::Lost)).is_some()
        {
            VoiceOrchestrator::queue_leave(s, None, None);
        }
        true
    }
}

impl VoiceOrchestrator {
    /// Nothing but the connection ended the held call.
    pub(super) fn lost_settled(&self, st: &mut State) {
        st.lost = None;
        let Some(owner) = st.held else { return };
        // After a resume the time before it counts, too.
        let away = (st.sessions.get(&owner.session_id))
            .and_then(|s| s.resumed_at)
            .filter(|(at, _)| at.elapsed() <= REPLAY_WINDOW + LOST_SETTLE)
            .map_or(Duration::ZERO, |(at, away)| away + at.elapsed());
        self.call_lost(st, owner, away);
        // A kick or a move told only now is about this call.
        if st.lost_call.is_some()
            && let Some(s) = st.sessions.get_mut(&owner.session_id)
        {
            s.server_left = Some((owner.channel, Instant::now()));
        }
    }

    /// The server, last heard `away` ago, no longer has the held call
    /// `owner`: joins it again, unless the user is on the way to another.
    pub(super) fn call_lost(&self, st: &mut State, owner: VoiceOwner, away: Duration) {
        let (session, channel) = (owner.session_id, owner.channel);
        let camera = st.media_owner == Some(owner)
            && st.media.camera != CameraState::Off
            && !st.videos.camera_off;
        let reason = DisconnectReason::ConnectionLost;
        self.end_by_server(st, session, owner, reason, CallOwnership::None);
        if st.sessions.values().any(|s| s.outstanding.is_some()) {
            return;
        }
        st.videos.lost(camera);
        st.sounds.lost();
        let now = Instant::now();
        st.lost_call = Some(LostCall {
            session,
            channel,
            next: Next::At(now),
            until: now + REJOIN_WITHIN.saturating_sub(away),
            failed: 0,
        });
        self.join_lost_call(st);
    }

    fn join_lost_call(&self, st: &mut State) {
        let Some(LostCall {
            session, channel, ..
        }) = st.lost_call
        else {
            return;
        };
        let Some(s) = st.sessions.get(&session) else {
            return;
        };
        if s.security.is_none() {
            // No token could be used.
            self.give_up_lost_call(st, session, CallEnd::Unsaid);
            return;
        }
        let handle = s.handle.clone();
        let room = handle.reserve(1 + usize::from(s.leave_unsent));
        let sent = room.is_ok_and(|mut room| {
            if let Some(s) = st.sessions.get_mut(&session)
                && let Some(cut) = s.cut
                && s.stays.iter().all(|x| x.request != cut.join.request)
            {
                // The `voice_leave` of that join may trail the new token.
                s.note_stay(cut.join.request, channel);
                s.answered_up_to(s.stays.len() - 1);
            }
            Self::send_join(st, session, channel, JoinWhy::Lost, None, &mut room).is_ok()
        });
        if let Some(lost) = st.lost_call.as_mut() {
            if sent {
                lost.next = Next::Answer;
            } else {
                lost.wait(Duration::ZERO);
            }
        }
    }

    /// Does what is due about the lost call.
    pub(super) fn run_lost_call(&self, st: &mut State, now: Instant) {
        let Some(lost) = st.lost_call else { return };
        if lost.due().is_none_or(|at| at > now) {
            return;
        }
        if let Next::Left(_) = lost.next
            && self.listed_for_good(st, lost)
        {
            return;
        }
        if lost.until > now {
            self.join_lost_call(st);
            return;
        }
        st.forget_lost_call(lost.session);
        self.notify_user(VoiceNotice::Failed {
            session: lost.session,
            channel: lost.channel,
            error: VoiceError::Connect,
            was_connected: true,
        });
    }

    /// The join `out` of the lost call did not go through; the caller has
    /// left what the server may have of it.
    pub(super) fn lost_join_failed(
        &self,
        st: &mut State,
        session: SessionId,
        out: Outstanding,
        failure: Failure,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if failure.unanswered() {
            s.cut = Some(CutSwitch {
                join: out,
                until: Instant::now() + CUT_WITHIN,
            });
        } else if failure.sent {
            // The server answers in order: the one before is told.
            s.cut = None;
        }
        let elsewhere = matches!(s.ownership, CallOwnership::ElsewhereOnAccount { .. });
        let end = match failure.code {
            _ if elsewhere => CallEnd::OtherDevice,
            Some(code) if !passes(Some(code)) => CallEnd::Refused(code),
            _ => {
                if let Some(lost) = st.lost_call_of(session) {
                    lost.wait(failure.retry_after.unwrap_or_default());
                }
                return;
            }
        };
        self.give_up_lost_call(st, session, end);
    }

    fn give_up_lost_call(&self, st: &mut State, session: SessionId, end: CallEnd) {
        let Some(channel) = st.lost_call_of(session).map(|l| l.channel) else {
            return;
        };
        st.forget_lost_call(session);
        self.notify_user(VoiceNotice::Disconnected {
            session,
            channel,
            end,
        });
    }

    /// Records the signed-in user of `session`. A lost call goes with the
    /// security of another one.
    pub(super) fn note_me(&self, st: &mut State, session: SessionId, me: UserId) {
        if st.sessions.get_mut(&session).is_some_and(|s| s.set_me(me)) {
            (self.counters.security_dropped).fetch_add(1, Ordering::Relaxed);
            self.give_up_lost_call(st, session, CallEnd::Unsaid);
        }
    }

    /// The connection of `session` is back after `away`: its lost call is
    /// over when that was too long.
    pub(super) fn keep_lost_call_after(&self, st: &mut State, session: SessionId, away: Duration) {
        let Some(lost) = st.lost_call_of(session) else {
            return;
        };
        if let Some(left) = REJOIN_WITHIN.checked_sub(away) {
            lost.until = lost.until.min(Instant::now() + left);
            return;
        }
        let channel = lost.channel;
        st.forget_lost_call(session);
        self.notify_user(VoiceNotice::EndedWhileAway { session, channel });
    }

    /// The connection of `session` is back: joins its lost call after `wait`,
    /// unless a join is on its way already.
    pub(super) fn retry_lost_call(st: &mut State, session: SessionId, wait: Duration) {
        if let Some(lost) = st.lost_call_of(session)
            && lost.next != Next::Answer
        {
            lost.next = Next::At(Instant::now() + wait);
            lost.failed = 0;
        }
    }

    /// As [`Self::retry_lost_call`], for a connection that went on: what the
    /// server listed before still counts.
    pub(super) fn resume_lost_call(st: &mut State, session: SessionId, wait: Duration) {
        if let Some(lost) = st.lost_call_of(session)
            && let Next::Left(until) = &mut lost.next
        {
            *until = Instant::now() + LEFT_WITHIN;
            return;
        }
        Self::retry_lost_call(st, session, wait);
    }

    /// The user left `channel`, by the server: that was an earlier join of
    /// the lost call.
    pub(super) fn lost_call_left(st: &mut State, session: SessionId, channel: ChannelId) {
        if let Some(lost) = st.lost_call_of(session)
            && lost.channel == channel
            && matches!(lost.next, Next::Left(_))
        {
            lost.next = Next::At(Instant::now());
        }
    }

    /// The server went on listing the user in the channel of the lost call,
    /// so they are there on another device. While the connection is away it
    /// cannot say more: returns whether that is waited for, or settled.
    fn listed_for_good(&self, st: &mut State, lost: LostCall) -> bool {
        let Some(s) = st.sessions.get_mut(&lost.session) else {
            return false;
        };
        let state = s.handle.state();
        if !matches!(*state.borrow(), ConnectionState::Connected { .. }) {
            let now = Instant::now();
            if let Some(lost) = st.lost_call.as_mut() {
                lost.next = Next::Left(lost.until.min(now + LEFT_WITHIN));
            }
            return lost.until > now;
        }
        let channel = lost.channel;
        s.ownership = CallOwnership::ElsewhereOnAccount { channel };
        st.changed = true;
        self.give_up_lost_call(st, lost.session, CallEnd::OtherDevice);
        true
    }

    /// The server lists the user of `session` in `channel`, and no call is
    /// held here: that is from a join of this client, or the account is in a
    /// call on another device. Never a leave from here.
    pub(super) fn listed_without_call(
        &self,
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
    ) {
        let lost = st.lost_call_of(session).copied();
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        let asked = s.outstanding.is_some_and(|o| o.channel == channel);
        if asked {
            return;
        }
        // A join of the lost call that got no answer, and is left.
        let now = Instant::now();
        let cut = (s.cut).is_some_and(|c| c.join.channel == channel && now < c.until);
        if cut && let Some(lost) = st.lost_call_of(session) {
            if let Next::At(_) = lost.next {
                lost.next = Next::Left(now + LEFT_WITHIN);
            }
            return;
        }
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        s.ownership = CallOwnership::ElsewhereOnAccount { channel };
        st.changed = true;
        // One that is out may still bring the call back here.
        if lost.is_some_and(|l| l.next != Next::Answer) {
            self.give_up_lost_call(st, session, CallEnd::OtherDevice);
        }
    }
}
