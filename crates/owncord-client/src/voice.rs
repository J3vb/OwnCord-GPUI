//! Voice orchestration and call ownership (section 9.2), step-1 skeleton.
//!
//! The orchestrator turns user intent and core's [`VoiceSignal`]s into
//! session commands and engine directives. It owns the one call of the
//! process and the per-session [`CallOwnership`]. All state sits behind one
//! `std::sync::Mutex` that is never held across `.await`; engine `submit`
//! and session commands are non-blocking, so they run under it, which keeps
//! directives in the order the decisions were made.
//!
//! Rules kept here:
//! - one `voice_join` outstanding per session; a `voice_token` is accepted
//!   only for it (by request id, otherwise by channel);
//! - `user_initiated` only for a user click;
//! - "Call moved to another device" sets `ElsewhereOnAccount` and never
//!   rejoins; a roster that lists the user without a local call sets
//!   `ElsewhereOnAccount`, never a leave;
//! - `voice_leave` only when `HeldHere`;
//! - after a `server_restart` drop a call held here rejoins with one
//!   ordinary `voice_join`.
//!
//! Engine frames (E2EE announce and offers, speaking, watch) are routed by
//! the voice lane; step 1 checks their owner and counts them.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_core::{LeaveOutcome, SessionCommand, SessionHandle, VoiceSignal, new_request_id};
use owncord_proto::payloads::VoiceStateRow;
use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use owncord_voice_api::{
    CallOwnership, DeviceSelection, DisconnectReason, JoinAttempt, KeyRole, VoiceDirective,
    VoiceEngine, VoiceInboundEvent, VoiceOutput, VoiceOwner, VoiceParticipant, VoiceToken,
};
use tokio::sync::{oneshot, watch};

use crate::error::ClientError;

/// Call ownership of every live session.
pub type OwnershipMap = BTreeMap<SessionId, CallOwnership>;

/// Diagnostics counters.
#[derive(Debug, Default)]
pub struct VoiceCounters {
    /// Signals dropped because the session's gate was closed.
    pub gated: AtomicU64,
    /// Tokens that matched no outstanding join.
    pub stray_tokens: AtomicU64,
    /// Engine outputs for an owner that is not the current call.
    pub stale_outputs: AtomicU64,
    /// Directives the engine refused as busy.
    pub engine_busy: AtomicU64,
}

#[derive(Debug, Clone, Copy)]
struct Outstanding {
    request: RequestId,
    channel: ChannelId,
    attempt: JoinAttempt,
}

#[derive(Debug)]
struct SessionVoice {
    handle: SessionHandle,
    gate_open: bool,
    me: Option<UserId>,
    outstanding: Option<Outstanding>,
    ownership: CallOwnership,
}

#[derive(Debug)]
struct State {
    sessions: HashMap<SessionId, SessionVoice>,
    /// The process's one call.
    held: Option<VoiceOwner>,
    attempt: JoinAttempt,
}

/// The voice orchestrator.
pub struct VoiceOrchestrator {
    engine: Arc<dyn VoiceEngine>,
    devices: watch::Receiver<DeviceSelection>,
    state: Mutex<State>,
    ownership: watch::Sender<OwnershipMap>,
    counters: VoiceCounters,
}

impl std::fmt::Debug for VoiceOrchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceOrchestrator").finish_non_exhaustive()
    }
}

fn participant(row: &VoiceStateRow) -> VoiceParticipant {
    VoiceParticipant {
        channel: row.channel_id,
        user: row.user_id,
        muted: row.muted,
        deafened: row.deafened,
        server_muted: row.server_muted,
        server_deafened: row.server_deafened,
        camera: row.camera,
        screenshare: row.screenshare,
    }
}

impl VoiceOrchestrator {
    /// An orchestrator driving `engine` with devices from `devices`.
    pub fn new(engine: Arc<dyn VoiceEngine>, devices: watch::Receiver<DeviceSelection>) -> Self {
        Self {
            engine,
            devices,
            state: Mutex::new(State {
                sessions: HashMap::new(),
                held: None,
                attempt: JoinAttempt(0),
            }),
            ownership: watch::Sender::new(OwnershipMap::new()),
            counters: VoiceCounters::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every critical section leaves the state whole before it can panic.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counters.
    pub fn counters(&self) -> &VoiceCounters {
        &self.counters
    }

    /// Follows call ownership.
    pub fn subscribe(&self) -> watch::Receiver<OwnershipMap> {
        self.ownership.subscribe()
    }

    /// Call ownership of `session` now.
    pub fn ownership(&self, session: SessionId) -> CallOwnership {
        self.ownership
            .borrow()
            .get(&session)
            .copied()
            .unwrap_or_default()
    }

    fn publish(&self, st: &State) {
        let map: OwnershipMap = st
            .sessions
            .iter()
            .map(|(id, s)| (*id, s.ownership))
            .collect();
        self.ownership.send_if_modified(|m| {
            let changed = *m != map;
            *m = map;
            changed
        });
    }

    fn submit(&self, d: VoiceDirective) {
        if self.engine.submit(d).is_err() {
            self.counters.engine_busy.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Registers a session (gate open).
    pub fn register(&self, session: SessionId, handle: SessionHandle) {
        let mut st = self.lock();
        st.sessions.insert(
            session,
            SessionVoice {
                handle,
                gate_open: true,
                me: None,
                outstanding: None,
                ownership: CallOwnership::None,
            },
        );
        self.publish(&st);
    }

    /// Joins `channel` on `session`. `user_initiated` only for a click. A
    /// call held anywhere is left first; a newer join replaces an
    /// outstanding one.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn join(
        &self,
        session: SessionId,
        channel: ChannelId,
        user_initiated: bool,
    ) -> Result<RequestId, ClientError> {
        let mut st = self.lock();
        if !st.sessions.get(&session).is_some_and(|s| s.gate_open) {
            return Err(ClientError::NoSession);
        }
        if let Some(owner) = st.held {
            // Moving between channels or sessions: the old call ends here.
            let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, None);
        }
        st.attempt = st.attempt.next();
        let attempt = st.attempt;
        let request = new_request_id();
        let s = st
            .sessions
            .get_mut(&session)
            .ok_or(ClientError::NoSession)?;
        s.handle.command(SessionCommand::VoiceJoin {
            request,
            channel,
            user_initiated,
        })?;
        s.outstanding = Some(Outstanding {
            request,
            channel,
            attempt,
        });
        Ok(request)
    }

    /// Leaves the call of `session` if it is held here; otherwise nothing is
    /// sent (a call on another device is never left from here). Returns
    /// whether the `voice_leave` reached the socket, when one was sent.
    pub fn leave(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        if let Some(s) = st.sessions.get_mut(&session) {
            s.outstanding = None;
        }
        let owner = st.held.filter(|o| o.session_id == session)?;
        let (tx, rx) = oneshot::channel();
        let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, Some(tx));
        Some(rx)
    }

    /// Ends the held call: bumps the attempt so late events cannot act on
    /// it, tells the engine, and (when `leave` is given) sends
    /// `voice_leave`. Returns whether the leave command was queued.
    fn end_held(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        reason: DisconnectReason,
        leave: Option<oneshot::Sender<LeaveOutcome>>,
    ) -> bool {
        st.held = None;
        st.attempt = st.attempt.next();
        self.submit(VoiceDirective::Disconnect { owner, reason });
        let mut queued = false;
        if let Some(s) = st.sessions.get_mut(&owner.session_id) {
            s.ownership = CallOwnership::None;
            let _ = s.handle.command(SessionCommand::SetCallHeld(None));
            let reply = leave.unwrap_or_else(|| oneshot::channel().0);
            queued = s
                .handle
                .command(SessionCommand::VoiceLeave { reply })
                .is_ok();
        }
        self.publish(st);
        queued
    }

    /// Teardown step 1 for voice: closes the session's gate; from now on
    /// its signals are dropped.
    pub fn close_gate(&self, session: SessionId) {
        let mut st = self.lock();
        if let Some(s) = st.sessions.get_mut(&session) {
            s.gate_open = false;
            s.outstanding = None;
        }
    }

    /// Teardown step 2: if the call is held on `session`, send
    /// `voice_leave` over the still-open socket and leave the room.
    pub fn teardown(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        let owner = st.held.filter(|o| o.session_id == session)?;
        let (tx, rx) = oneshot::channel();
        let _ = self.end_held(&mut st, owner, DisconnectReason::SessionEnded, Some(tx));
        Some(rx)
    }

    /// Forgets a session after teardown.
    pub fn unregister(&self, session: SessionId) {
        let mut st = self.lock();
        st.sessions.remove(&session);
        self.publish(&st);
    }

    /// Checks an engine output's owner. Returns `true` when it belongs to
    /// the current call; stale outputs are counted and dropped.
    pub fn accept_output(&self, output: &VoiceOutput) -> bool {
        let ok = self.lock().held == Some(output.owner);
        if !ok {
            self.counters.stale_outputs.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// One signal from `session`'s core, in order.
    pub fn on_signal(&self, session: SessionId, signal: VoiceSignal) {
        let mut st = self.lock();
        if !st.sessions.get(&session).is_some_and(|s| s.gate_open) {
            self.counters.gated.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let held_here = st.held.filter(|o| o.session_id == session);
        match signal {
            VoiceSignal::Token {
                channel,
                request,
                url,
                direct_url: _,
                token,
                key_holder,
            } => self.on_token(&mut st, session, channel, request, url, token, key_holder),
            VoiceSignal::Ready { me, roster } => {
                self.on_roster(&mut st, session, Some(me), &roster, held_here);
            }
            VoiceSignal::Resync { roster } => {
                self.on_roster(&mut st, session, None, &roster, held_here);
            }
            VoiceSignal::Resumed { me, after_restart } => {
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.me = Some(me);
                }
                if let Some(owner) = held_here {
                    if after_restart {
                        // The server lost the call with its restart: one
                        // ordinary voice_join brings it back.
                        drop(st);
                        let _ = self.join(session, owner.channel, false);
                        return;
                    }
                    self.submit(VoiceDirective::Resumed { owner });
                }
            }
            VoiceSignal::State(row) => {
                if let Some(owner) = held_here
                    && row.channel_id == owner.channel
                {
                    self.submit(VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::State(participant(&row)),
                    });
                }
                self.on_roster_entry(&mut st, session, &row, held_here);
            }
            VoiceSignal::Left { channel, user } => {
                if let Some(owner) = held_here
                    && channel == owner.channel
                {
                    self.submit(VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Left { channel, user },
                    });
                }
                if let Some(s) = st.sessions.get_mut(&session)
                    && s.me == Some(user)
                    && s.ownership == (CallOwnership::ElsewhereOnAccount { channel })
                {
                    s.ownership = CallOwnership::None;
                    self.publish(&st);
                }
            }
            VoiceSignal::Moved { to } => {
                if let Some(owner) = held_here {
                    self.submit(VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Moved { to },
                    });
                }
            }
            VoiceSignal::Disconnected {
                channel,
                moved_to_other_device,
            } => {
                // Ignored for the call unless this session holds it.
                let Some(owner) = held_here else { return };
                st.held = None;
                st.attempt = st.attempt.next();
                let reason = if moved_to_other_device {
                    DisconnectReason::MovedToOtherDevice
                } else {
                    DisconnectReason::RemovedByServer
                };
                self.submit(VoiceDirective::Disconnect { owner, reason });
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.ownership = if moved_to_other_device {
                        CallOwnership::ElsewhereOnAccount {
                            channel: channel.unwrap_or(owner.channel),
                        }
                    } else {
                        CallOwnership::None
                    };
                    let _ = s.handle.command(SessionCommand::SetCallHeld(None));
                }
                self.publish(&st);
            }
            VoiceSignal::JoinFailed { request, .. } => {
                if let Some(s) = st.sessions.get_mut(&session)
                    && s.outstanding.is_some_and(|o| o.request == request)
                {
                    s.outstanding = None;
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one call site, the fields of one signal"
    )]
    fn on_token(
        &self,
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
        request: Option<RequestId>,
        url: String,
        token: secrecy::SecretString,
        key_holder: bool,
    ) {
        let attempt = st.attempt;
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        let matches = s.outstanding.is_some_and(|o| {
            o.attempt == attempt && request.map_or(o.channel == channel, |r| r == o.request)
        });
        let Some(out) = s.outstanding.take().filter(|_| matches) else {
            self.counters.stray_tokens.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let owner = VoiceOwner {
            session_id: session,
            channel: out.channel,
            join_attempt: out.attempt,
            request_id: out.request,
        };
        s.ownership = CallOwnership::HeldHere(owner);
        let _ = s
            .handle
            .command(SessionCommand::SetCallHeld(Some(out.channel)));
        st.held = Some(owner);
        self.submit(VoiceDirective::Connect {
            owner,
            url: url.into(),
            token: VoiceToken(token),
            initial_role: if key_holder {
                KeyRole::Holder
            } else {
                KeyRole::Member
            },
            devices: self.devices.borrow().clone(),
        });
        self.publish(st);
    }

    fn on_roster(
        &self,
        st: &mut State,
        session: SessionId,
        me: Option<UserId>,
        roster: &[VoiceStateRow],
        held_here: Option<VoiceOwner>,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if me.is_some() {
            s.me = me;
        }
        let Some(me) = s.me else { return };
        if let Some(owner) = held_here {
            let participants = roster
                .iter()
                .filter(|r| r.channel_id == owner.channel)
                .map(participant)
                .collect();
            self.submit(VoiceDirective::Signal {
                owner,
                event: VoiceInboundEvent::Roster {
                    channel: owner.channel,
                    participants,
                },
            });
            return;
        }
        let mine = roster
            .iter()
            .find(|r| r.user_id == me)
            .map(|r| r.channel_id);
        let pending = s.outstanding.map(|o| o.channel);
        s.ownership = match mine {
            Some(c) if pending != Some(c) => CallOwnership::ElsewhereOnAccount { channel: c },
            Some(_) => s.ownership,
            None => CallOwnership::None,
        };
        self.publish(st);
    }

    fn on_roster_entry(
        &self,
        st: &mut State,
        session: SessionId,
        row: &VoiceStateRow,
        held_here: Option<VoiceOwner>,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if held_here.is_some() || s.me != Some(row.user_id) {
            return;
        }
        if s.outstanding.is_some_and(|o| o.channel == row.channel_id) {
            return;
        }
        // The user is in voice without a local call: another device holds
        // it. Never a leave from here.
        s.ownership = CallOwnership::ElsewhereOnAccount {
            channel: row.channel_id,
        };
        self.publish(st);
    }
}
