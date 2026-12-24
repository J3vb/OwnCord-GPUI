//! What becomes of a call when the connection of its session is back.

use std::time::Duration;

use owncord_proto::payloads::{CallEnd, VoiceStateRow};
use owncord_proto::{SessionId, UserId};
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceDirective, VoiceOwner};
use tokio::time::Instant;

use super::{JoinWhy, LOST_SETTLE, REJOIN_WITHIN, State, Told, VoiceNotice, VoiceOrchestrator};

/// The fields of a [`VoiceSignal::Ready`](owncord_core::VoiceSignal::Ready).
pub(super) struct ReadySignal {
    pub(super) me: UserId,
    pub(super) roster: Vec<VoiceStateRow>,
    pub(super) after_restart: bool,
    pub(super) complete: bool,
    pub(super) away: Duration,
}

impl VoiceOrchestrator {
    /// The server told its whole state again.
    pub(super) fn on_ready(
        &self,
        st: &mut State,
        session: SessionId,
        held: Option<VoiceOwner>,
        ready: ReadySignal,
    ) {
        let ReadySignal {
            me,
            roster,
            after_restart,
            complete,
            away,
        } = ready;
        let held_here = self.keep_after(st, held, away);
        self.keep_lost_call_after(st, session, away);
        Self::retry_lost_call(st, session, Duration::ZERO);
        // Without `complete`, the entry that could not be read may be the
        // user's own: the call goes on, with the others listed.
        let listed = |c| (roster.iter()).any(|r| r.user_id == me && r.channel_id == c);
        let kept = held_here.filter(|o| !after_restart && (!complete || listed(o.channel)));
        if let Some(s) = st.sessions.get_mut(&session) {
            s.server_left = None;
            // A new socket: no older `voice_leave` comes any more. A join of
            // the lost call can be out on it already, behind a leave.
            if s.outstanding.is_none_or(|o| o.why != JoinWhy::Lost) {
                s.keep_only_stay(kept.map(|o| o.request_id));
            }
            s.spare = None;
            s.late_refresh = None;
            s.forget_old_cut(away);
        }
        if let Some(owner) = held_here
            && !after_restart
            && kept.is_none()
        {
            let mine = roster.iter().find(|r| r.user_id == me);
            let cut = mine.and_then(|row| st.take_cut(session, row.channel_id));
            if let Some(join) = cut {
                self.finish_switch(st, owner, join);
                self.on_roster(st, session, Some(me), &roster, None, None);
                return;
            }
            // The server no longer has the call.
            let elsewhere = mine.is_some();
            if elsewhere {
                self.notify_user(VoiceNotice::Disconnected {
                    session,
                    channel: owner.channel,
                    end: CallEnd::OtherDevice,
                });
                self.end_by_server(
                    st,
                    session,
                    owner,
                    DisconnectReason::MovedToOtherDevice,
                    CallOwnership::None,
                );
            }
            self.on_roster(st, session, Some(me), &roster, None, None);
            if !elsewhere {
                // Away longer than the server keeps a call.
                self.call_lost(st, owner, away);
            }
            return;
        }
        self.on_roster(st, session, Some(me), &roster, held_here, None);
        if let Some(owner) = held_here {
            Self::refresh_soon(st, owner);
        } else if st.lost_call_of(session).is_some()
            && complete
            && !roster.iter().any(|r| r.user_id == me)
            && let Some(s) = st.sessions.get_mut(&session)
        {
            // The server did not take the last join, or left it.
            s.cut = None;
        }
    }

    /// The server went on where the connection dropped.
    pub(super) fn on_resumed(
        &self,
        st: &mut State,
        session: SessionId,
        held: Option<VoiceOwner>,
        (me, after_restart, away): (UserId, bool, Duration),
    ) {
        let held_here = self.keep_after(st, held, away);
        self.keep_lost_call_after(st, session, away);
        if let Some(s) = st.sessions.get_mut(&session) {
            let now = Instant::now();
            s.resumed_at = Some((now, away));
            s.late_refresh = None;
            s.earlier_joins_are_over();
            s.forget_old_cut(away);
            s.cut_is_told(now);
        }
        self.note_me(st, session, me);
        if let Some(owner) = held_here {
            if after_restart {
                // The server lost the call with its restart: one
                // ordinary voice_join brings it back.
                self.call_lost(st, owner, away);
                return;
            }
            // What was missed comes first.
            st.lost = st.lost.map(|_| Instant::now() + LOST_SETTLE);
            Self::refresh_soon(st, owner);
            self.submit(st, VoiceDirective::Resumed { owner });
            // A resumed socket gets no roster: frames queued while
            // it was down were never written, so the row is
            // restated (the current client's `wsHandlers.ts`).
            st.told = Told::default();
            st.videos.trust_row();
            self.sync_self(st, owner);
        } else {
            // What was missed comes first here, too.
            let wait = if after_restart {
                Duration::ZERO
            } else {
                LOST_SETTLE
            };
            Self::resume_lost_call(st, session, wait);
        }
    }

    /// The connection is back after `away`. Returns the held call `held`,
    /// unless that was too long: then it is over. The `voice_leave` is for a
    /// server that still lists this client; the others ignore it.
    fn keep_after(
        &self,
        st: &mut State,
        held: Option<VoiceOwner>,
        away: Duration,
    ) -> Option<VoiceOwner> {
        let owner = held?;
        if away <= REJOIN_WITHIN {
            return Some(owner);
        }
        self.notify_user(VoiceNotice::EndedWhileAway {
            session: owner.session_id,
            channel: owner.channel,
        });
        let _ = self.end_held(st, owner, DisconnectReason::ConnectionLost, None);
        None
    }
}
