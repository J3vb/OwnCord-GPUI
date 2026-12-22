//! Voice orchestration and call ownership (section 9.2), step-1 skeleton.
//!
//! The orchestrator turns user intent and core's [`VoiceSignal`]s into
//! session commands and engine directives. It owns the one call of the
//! process and the per-session [`CallOwnership`]. All state sits behind one
//! `std::sync::Mutex` that is never held across `.await`; engine `submit`
//! and session commands are non-blocking, so they run under it, which keeps
//! directives in the order the decisions were made. The ownership `watch`
//! is published after the state lock is released (no other lock is taken
//! under it); a generation number keeps the latest decision's map.
//!
//! Rules kept here:
//! - one `voice_join` outstanding per session; a `voice_token` is accepted
//!   only for it (by request id, otherwise by channel);
//! - `user_initiated` only for a user click;
//! - "Call moved to another device" sets `ElsewhereOnAccount` and never
//!   rejoins; a roster that lists the user without a local call sets
//!   `ElsewhereOnAccount`, never a leave;
//! - `voice_leave` for a call held here, and for a join this client gave up
//!   on (the user left before the token came, a token arrived for no
//!   outstanding join, the session ended with a join outstanding): on a
//!   socket with no membership the server does nothing with it;
//! - the server ending the call (a `voice_leave` broadcast for the user in
//!   the held channel, or a `ready` roster without the user) ends the held
//!   call without a `voice_leave`;
//! - after a `server_restart` drop, or a `voice_moved`, a call held here
//!   (or a join still outstanding, as a join-to-create hub is answered with
//!   `voice_moved` reason `temp_room`) rejoins with one ordinary
//!   `voice_join`, decided under the lock;
//! - a `voice_leave` the session's command queue had no room for stays
//!   pending: it is queued before the session's next join, on its next
//!   signal, or at teardown (owed when it cannot be written there);
//! - a join reserves room in the session's command queue for everything it
//!   queues there before it ends a held call or bumps the attempt, so a
//!   `Busy` answer changes nothing;
//! - a `Resync` that stands in for dropped call signals ends a held call
//!   the roster no longer lists and gives up an outstanding join with a
//!   `voice_leave`;
//! - a call signal the engine refuses as busy is owed to the held call and
//!   rebuilt by a resync core is asked for, so the engine still gets every
//!   peer's latest announce (a refused offer makes that resync lossy, and
//!   the engine announces again);
//! - the user's mute, deafen and per-peer volumes are kept here and handed
//!   to the engine right after each `Connect` (a first join and every
//!   rejoin), in order behind it, so a call never starts in another state
//!   than the user's; a change while a call is held goes to it at once;
//! - the user's own mute and deafen reach the server too (`voice_mute`,
//!   `voice_deafen`) so the others see them: at once on a change while a
//!   call is held, and restated whenever the server's row for the user can
//!   differ (after a `Connect`, the server writes the row's own mute and
//!   deafen fresh and restores a moderator's; after a `ready` or resync
//!   roster, which shows the row; after a socket resumed by replay),
//!   except where a moderator's mute or deafen is in force (the current
//!   client's `restateSelfVoiceState`);
//! - a peer's own speaking ring (`voice_speaking`) is worth nothing late:
//!   one the engine has no room for is dropped, without a resync;
//! - what the user has to be told once (a refused join, a call ended or
//!   moved by the server, a device that fails) goes out as [`VoiceNotice`];
//! - [`CallStatus`] tells the UI about the call: a join waiting for its
//!   token, or the held call with what the engine last reported for it.
//!
//! Engine frames (E2EE announce and offers, speaking, watch) go to the held
//! call's session; frames for another call are counted and dropped. The lock
//! of the saved volumes ([`ServerVolumes`]) is a leaf taken under the state
//! lock.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_core::{
    Busy, CommandRoom, LeaveOutcome, SessionCommand, SessionHandle, VoiceFrame, VoiceSignal,
    new_request_id,
};
use owncord_crypto::IdentityKey;
use owncord_proto::payloads::{
    Auth, VoiceDeafen, VoiceE2eeAnnounceIn, VoiceE2eeAnnounceOut, VoiceE2eeOfferOut, VoiceMute,
    VoiceSpeak, VoiceStateRow, VoiceWatch,
};
use owncord_proto::{ChannelId, RequestId, SessionId, UserId, WsErrorCode};
use owncord_voice_api::{
    CallOwnership, CallSecurity, DeviceReport, DeviceSelection, DeviceStatus, DisconnectReason,
    EngineState, JoinAttempt, KeyRole, OutboundSignal, PeerAnnounce, PeerOffer, PeerVolume,
    VoiceDirective, VoiceEngine, VoiceError, VoiceInboundEvent, VoiceOutput, VoiceOutputKind,
    VoiceOwner, VoiceParticipant, VoiceToken,
};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::error::ClientError;
use crate::peer_volumes::ServerVolumes;

/// Call ownership of every live session.
pub type OwnershipMap = BTreeMap<SessionId, CallOwnership>;

/// What the engine last reported for the held call (the voice panel,
/// UI-11).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallMedia {
    /// The engine's latest state; `None` until it reports one.
    pub state: Option<EngineState>,
    /// The failure that ended the media, if any: a room that could not be
    /// joined or kept ([`VoiceError::Connect`]), end-to-end encryption
    /// ([`VoiceError::E2ee`]) or the call held elsewhere. Cleared when the
    /// engine connects again.
    pub error: Option<VoiceError>,
    /// The engine was connected in this call at least once.
    pub was_connected: bool,
    /// Round trip to the media server, from the engine's statistics.
    pub rtt_ms: Option<u32>,
    /// Everyone who speaks now, this user included, by user id; nobody
    /// while the call is not connected.
    pub speaking: Arc<[UserId]>,
}

impl CallMedia {
    fn note(&mut self, kind: &VoiceOutputKind) {
        match kind {
            VoiceOutputKind::State(state) => {
                if matches!(state, EngineState::Connected { .. }) {
                    self.was_connected = true;
                    self.error = None;
                } else {
                    // Both were about the room that is gone.
                    self.speaking = Arc::default();
                    self.rtt_ms = None;
                }
                self.state = Some(state.clone());
            }
            VoiceOutputKind::Stats(stats) => self.rtt_ms = stats.rtt_ms,
            VoiceOutputKind::Error(
                e @ (VoiceError::Connect | VoiceError::E2ee(_) | VoiceError::HeldElsewhere),
            ) => self.error = Some(e.clone()),
            VoiceOutputKind::Speaking(users)
                if matches!(self.state, Some(EngineState::Connected { .. })) =>
            {
                self.speaking = users.clone();
            }
            _ => {}
        }
    }
}

/// Something about voice the user has to be told once; the words are the
/// UI's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VoiceNotice {
    /// A join did not go through.
    JoinRefused {
        /// The session it was sent on.
        session: SessionId,
        /// The voice channel.
        channel: ChannelId,
        /// Why the server refused it; `None` when its answer was lost.
        code: Option<WsErrorCode>,
    },
    /// The server ended the call held here.
    Disconnected {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
        /// The account's call goes on, on another device.
        moved_to_other_device: bool,
    },
    /// The server moved the call held here to another channel; this client
    /// follows it there.
    Moved {
        /// The call's session.
        session: SessionId,
        /// The new channel.
        to: ChannelId,
        /// The moderator who did it, if one did.
        by: Option<UserId>,
        /// Moved to the AFK channel for being idle.
        afk: bool,
    },
    /// A device class failed or was replaced during the call (never
    /// [`DeviceStatus::Working`]).
    Device(DeviceReport),
    /// The microphone could not be sent to the call; it is tried again.
    MicrophoneNotSent,
}

/// Notices waiting for the UI at most; one more is dropped and counted.
const NOTICE_QUEUE: usize = 16;

/// Where the process's one call is, for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CallStatus {
    /// No call, and no join waiting.
    #[default]
    Idle,
    /// A `voice_join` waits for its token.
    Joining {
        /// The session it was sent on.
        session: SessionId,
        /// The voice channel.
        channel: ChannelId,
        /// The server moved the user there; they did not pick it.
        moved: bool,
    },
    /// This client holds the call.
    Held {
        /// The call.
        owner: VoiceOwner,
        /// What the engine reported for it.
        media: CallMedia,
        /// The server moved the user there; they did not pick it.
        moved: bool,
    },
}

/// The server's row for this user in the held call: what it shows the
/// others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct OwnRow {
    muted: bool,
    deafened: bool,
    server_muted: bool,
    server_deafened: bool,
}

impl OwnRow {
    fn of(row: &VoiceStateRow) -> Self {
        Self {
            muted: row.muted,
            deafened: row.deafened,
            server_muted: row.server_muted,
            server_deafened: row.server_deafened,
        }
    }
}

/// What this client last queued to the server about its own mute and
/// deafen in the held call, per field; `None` where the server's row is
/// the better guess (no frame since the row was last read as a whole).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Told {
    muted: Option<bool>,
    deafened: Option<bool>,
}

/// The server takes at most this many `voice_mute`, and as many
/// `voice_deafen`, per [`SELF_FRAME_WINDOW`] from one user.
const SELF_FRAMES_PER_WINDOW: usize = 2;
/// The server's window is one second; the margin covers the frames
/// arriving closer together than they were sent.
const SELF_FRAME_WINDOW: Duration = Duration::from_millis(1_100);

/// The send times of the last own-state frames of one kind.
#[derive(Debug, Default)]
struct SelfBudget(VecDeque<Instant>);

impl SelfBudget {
    /// `Ok` when a frame may go at `now`, else when one may.
    fn check(&self, now: Instant) -> Result<(), Instant> {
        match self.0.front() {
            Some(first) if self.0.len() >= SELF_FRAMES_PER_WINDOW => {
                let free = *first + SELF_FRAME_WINDOW;
                if free <= now { Ok(()) } else { Err(free) }
            }
            _ => Ok(()),
        }
    }

    fn spend(&mut self, now: Instant) {
        if self.0.len() >= SELF_FRAMES_PER_WINDOW {
            self.0.pop_front();
        }
        self.0.push_back(now);
    }
}

/// Diagnostics counters.
#[derive(Debug, Default)]
pub struct VoiceCounters {
    /// Signals dropped because the session's gate was closed.
    pub gated: AtomicU64,
    /// Call frames not sent: over the protocol's limits or a full command
    /// queue.
    pub frames_dropped: AtomicU64,
    /// Peer announces and offers that arrived with no call held here.
    pub unheld_e2ee: AtomicU64,
    /// Tokens that matched no outstanding join.
    pub stray_tokens: AtomicU64,
    /// Call security dropped because `auth_ok` named another user than it
    /// was set for.
    pub security_dropped: AtomicU64,
    /// Engine outputs for an owner that is not the current call.
    pub stale_outputs: AtomicU64,
    /// Directives the engine refused as busy.
    pub engine_busy: AtomicU64,
    /// Resyncs asked of core to rebuild call signals the engine refused.
    pub resyncs_asked: AtomicU64,
    /// Notices the UI had no room for.
    pub notices_dropped: AtomicU64,
}

/// The fields of a [`VoiceSignal::Token`].
struct TokenSignal {
    channel: ChannelId,
    request: Option<RequestId>,
    url: String,
    token: secrecy::SecretString,
    key_holder: bool,
}

#[derive(Debug, Clone, Copy)]
struct Outstanding {
    request: RequestId,
    channel: ChannelId,
    attempt: JoinAttempt,
    /// A moderator (or the server) moved the user there.
    moved: bool,
}

#[derive(Debug)]
struct SessionVoice {
    handle: SessionHandle,
    gate_open: bool,
    me: Option<UserId>,
    outstanding: Option<Outstanding>,
    ownership: CallOwnership,
    /// The gate closed with a join outstanding: teardown sends
    /// `voice_leave`.
    leave_on_teardown: bool,
    /// The server ended the held call in this channel with a `voice_leave`
    /// broadcast; a `voice_moved` that follows rejoins. Cleared by any join.
    server_left: Option<ChannelId>,
    /// A `voice_leave` found the command queue full and is still to be
    /// queued.
    leave_unsent: bool,
    /// E2EE identity and pins for this session's calls; a join is refused
    /// until it is set (E2E-5).
    security: Option<CallSecurity>,
    /// The identity public key the session sent in `auth`, if any: the key
    /// in `security` must be the same.
    auth_identity: Option<String>,
    /// Playback volumes the user set for people on this session's server
    /// (user ids are per server).
    volumes: ServerVolumes,
}

/// Call signals of the held call the engine refused: a resync from core
/// rebuilds them.
#[derive(Debug, Clone, Copy)]
struct OwedResync {
    /// The call they were for; dropped once another call (or none) is held.
    owner: VoiceOwner,
    /// An offer, or a lossy resync, was among them: the engine is told
    /// signals were lost, so it announces again.
    lost: bool,
    /// A `VoiceResync` is queued on the owner's session and its resync has
    /// not come yet.
    asked: bool,
}

#[derive(Debug)]
struct State {
    sessions: HashMap<SessionId, SessionVoice>,
    /// The process's one call.
    held: Option<VoiceOwner>,
    /// The server moved the user into `held`'s channel.
    held_moved: bool,
    attempt: JoinAttempt,
    /// Call signals of the held call the engine refused.
    resync: Option<OwedResync>,
    /// Directives other than call signals that the engine refused, in
    /// order; nothing is handed to the engine before them. At most the
    /// `Disconnect` of a call the engine joined, then the `Connect`, one
    /// `Resumed`, one `SetMuted`, one `SetDeafened`, one `SetPeerVolumes`
    /// and one `SetPeerVolume` per peer changed since of the current call.
    pending: VecDeque<VoiceDirective>,
    /// The user muted the microphone (every call, until unmuted).
    muted: bool,
    /// The user deafened (every call, until undeafened).
    deafened: bool,
    /// The engine is being closed: nothing more is handed to it.
    closed: bool,
    /// What the engine reported for `media_owner`'s call.
    media: CallMedia,
    /// The call `media` is about.
    media_owner: Option<VoiceOwner>,
    /// The server's row for this user in the held call, once a roster or
    /// state showed it; `None` after a `Connect` (a fresh row).
    own_row: Option<OwnRow>,
    /// Own-state frames queued for the held call.
    told: Told,
    /// What the engine was last handed for the held call: (muted,
    /// deafened), a moderator's mute and deafen included.
    engine_audio: (bool, bool),
    /// The server's budget for `voice_mute` and `voice_deafen`.
    mute_budget: SelfBudget,
    deafen_budget: SelfBudget,
    /// When an own-state frame held back by the budget may go.
    self_due: Option<Instant>,
    /// The call status published last.
    status: CallStatus,
    /// Ownership changed since the last publish.
    changed: bool,
    /// Bumped per publish, under the lock.
    generation: u64,
}

impl SessionVoice {
    /// Queues `cmd`, in `room` when one was reserved on this session.
    fn command(&self, room: Option<&mut CommandRoom<'_>>, cmd: SessionCommand) -> Result<(), Busy> {
        match room {
            Some(r) => r.send(cmd),
            None => self.handle.command(cmd),
        }
    }

    /// Records the signed-in user. Security set for another user (before
    /// `auth_ok` named this one) is dropped, so later joins are refused, and
    /// an outstanding join is given up: its token then counts as stray and
    /// is left. Returns whether security was dropped.
    fn set_me(&mut self, me: UserId) -> bool {
        self.me = Some(me);
        if self.security.as_ref().is_some_and(|sec| sec.me != me) {
            self.security = None;
            self.outstanding = None;
            return true;
        }
        false
    }
}

/// The voice orchestrator.
pub struct VoiceOrchestrator {
    engine: Arc<dyn VoiceEngine>,
    devices: watch::Receiver<DeviceSelection>,
    state: Mutex<State>,
    ownership: watch::Sender<OwnershipMap>,
    /// The generation of the map in `ownership`; read and written only
    /// inside the watch's `send_if_modified`.
    published: AtomicU64,
    call: watch::Sender<CallStatus>,
    /// The generation of the status in `call`, as `published`.
    call_published: AtomicU64,
    counters: VoiceCounters,
    /// Woken when something the engine refused is owed; the client's retry
    /// task then calls [`VoiceOrchestrator::retry_owed`] until it is not.
    retry: Notify,
    /// Woken when an own-state frame waits for the server's budget; the
    /// client's pacing task then calls
    /// [`VoiceOrchestrator::send_due_self_frames`] at
    /// [`VoiceOrchestrator::self_frames_due`].
    pace: Notify,
    notices: mpsc::Sender<VoiceNotice>,
    /// Taken once by the UI.
    notices_rx: Mutex<Option<mpsc::Receiver<VoiceNotice>>>,
}

impl std::fmt::Debug for VoiceOrchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceOrchestrator").finish_non_exhaustive()
    }
}

/// Most ids a `voice_watch` may carry (protocol.md).
const MAX_WATCHED: usize = 16;
/// Longest key text the server accepts.
const MAX_KEY_TEXT: usize = 128;

/// The wire frame for an engine signal, or `None` when it breaks the
/// server's limits (the server would refuse it).
fn wire_frame(sig: &OutboundSignal) -> Option<VoiceFrame> {
    let key = |t: &Arc<str>| (t.len() <= MAX_KEY_TEXT).then(|| t.to_string());
    Some(match sig {
        OutboundSignal::Announce {
            public_key,
            signature,
            identity_public_key,
            video_decode,
            key_slots,
            bound_offers,
        } => VoiceFrame::Announce(VoiceE2eeAnnounceOut {
            public_key: key(public_key)?,
            signature: key(signature)?,
            identity_public_key: key(identity_public_key)?,
            video_decode: video_decode.iter().map(ToString::to_string).collect(),
            key_slots: *key_slots,
            bound_offers: *bound_offers,
        }),
        OutboundSignal::Offer {
            target,
            encrypted_key,
            iv,
        } => VoiceFrame::Offer(VoiceE2eeOfferOut {
            target_user_id: *target,
            encrypted_key: key(encrypted_key)?,
            iv: key(iv)?,
        }),
        OutboundSignal::Speak(on) => VoiceFrame::Speak(VoiceSpeak { speaking: *on }),
        OutboundSignal::Watch { screens, music } => {
            if screens.len() > MAX_WATCHED {
                return None;
            }
            VoiceFrame::Watch(VoiceWatch {
                user_ids: screens.clone(),
                music_id: *music,
            })
        }
        _ => return None,
    })
}

fn peer_announce(a: &VoiceE2eeAnnounceIn) -> PeerAnnounce {
    PeerAnnounce {
        user: a.user_id,
        public_key: a.public_key.as_str().into(),
        signature: a.signature.as_str().into(),
        identity_public_key: a.identity_public_key.as_deref().map(Arc::from),
        video_decode: a
            .video_decode
            .iter()
            .map(|c| Arc::from(c.as_str()))
            .collect(),
        key_slots: a.key_slots,
        bound_offers: a.bound_offers,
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
        let (notices, notices_rx) = mpsc::channel(NOTICE_QUEUE);
        Self {
            engine,
            devices,
            state: Mutex::new(State {
                sessions: HashMap::new(),
                held: None,
                held_moved: false,
                attempt: JoinAttempt(0),
                resync: None,
                pending: VecDeque::new(),
                muted: false,
                deafened: false,
                closed: false,
                media: CallMedia::default(),
                media_owner: None,
                own_row: None,
                told: Told::default(),
                engine_audio: (false, false),
                mute_budget: SelfBudget::default(),
                deafen_budget: SelfBudget::default(),
                self_due: None,
                status: CallStatus::Idle,
                changed: false,
                generation: 0,
            }),
            ownership: watch::Sender::new(OwnershipMap::new()),
            published: AtomicU64::new(0),
            call: watch::Sender::new(CallStatus::Idle),
            call_published: AtomicU64::new(0),
            counters: VoiceCounters::default(),
            retry: Notify::new(),
            pace: Notify::new(),
            notices,
            notices_rx: Mutex::new(Some(notices_rx)),
        }
    }

    /// The notices for the user; `None` when taken before.
    pub fn take_notices(&self) -> Option<mpsc::Receiver<VoiceNotice>> {
        self.notices_rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Tells the UI; never waits.
    fn notify_user(&self, notice: VoiceNotice) {
        if self.notices.try_send(notice).is_err() {
            self.counters
                .notices_dropped
                .fetch_add(1, Ordering::Relaxed);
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

    /// Follows the call status.
    pub fn subscribe_call(&self) -> watch::Receiver<CallStatus> {
        self.call.subscribe()
    }

    /// The call status now.
    pub fn call_status(&self) -> CallStatus {
        self.call.borrow().clone()
    }

    /// The call status `st` describes.
    fn status_of(st: &State) -> CallStatus {
        if let Some(owner) = st.held {
            let media = if st.media_owner == Some(owner) {
                st.media.clone()
            } else {
                CallMedia::default()
            };
            return CallStatus::Held {
                owner,
                media,
                moved: st.held_moved,
            };
        }
        st.sessions
            .iter()
            .find_map(|(id, s)| {
                s.outstanding
                    .filter(|o| o.attempt == st.attempt)
                    .map(|o| CallStatus::Joining {
                        session: *id,
                        channel: o.channel,
                        moved: o.moved,
                    })
            })
            .unwrap_or_default()
    }

    /// Releases the state lock, then publishes the ownership map and the
    /// call status if they changed. A value built under a later lock always
    /// wins, whatever order the publishes run in.
    fn release(&self, mut st: MutexGuard<'_, State>) {
        let status = Self::status_of(&st);
        let status_changed = status != st.status;
        let changed = std::mem::take(&mut st.changed);
        if !changed && !status_changed {
            return;
        }
        st.generation = st.generation.wrapping_add(1);
        let generation = st.generation;
        let map: Option<OwnershipMap> = changed.then(|| {
            st.sessions
                .iter()
                .map(|(id, s)| (*id, s.ownership))
                .collect()
        });
        if status_changed {
            st.status = status.clone();
        }
        drop(st);
        if status_changed {
            self.call.send_if_modified(|c| {
                // As the ownership map below.
                if generation <= self.call_published.load(Ordering::Relaxed) {
                    return false;
                }
                self.call_published.store(generation, Ordering::Relaxed);
                let changed = *c != status;
                *c = status;
                changed
            });
        }
        let Some(map) = map else {
            return;
        };
        self.ownership.send_if_modified(|m| {
            // Runs under the watch's lock, so this check and store are one
            // step for every publisher.
            if generation <= self.published.load(Ordering::Relaxed) {
                return false;
            }
            self.published.store(generation, Ordering::Relaxed);
            let changed = *m != map;
            *m = map;
            changed
        });
    }

    /// Hands `d` to the engine, after any directives it refused before.
    ///
    /// A call signal that cannot be handed over is owed to its call and
    /// rebuilt by a resync from core: asked for at once, except when the
    /// signal is itself a resync, which is asked for again only on a later
    /// core signal, an accepted directive or the retry timer, so a busy
    /// engine and core never trade resyncs in a loop (G-205). Any other
    /// directive is kept, in order, and handed over first next time
    /// (`pending`); a `Disconnect` replaces a kept `Connect` or `Resumed`
    /// of the same call.
    fn submit(&self, st: &mut State, d: VoiceDirective) {
        if st.closed {
            return;
        }
        let signal = match &d {
            VoiceDirective::Signal { owner, event } => Some((
                *owner,
                matches!(
                    event,
                    VoiceInboundEvent::Offer(_) | VoiceInboundEvent::Resync { lost: true, .. }
                ),
                matches!(event, VoiceInboundEvent::Resync { .. }),
            )),
            _ => None,
        };
        let resync = signal.is_some_and(|(_, _, resync)| resync);
        if self.flush_pending(st) {
            let kept = signal.is_none().then(|| d.clone());
            if self.engine.submit(d).is_ok() {
                if !resync {
                    self.ask_resync(st);
                }
                return;
            }
            self.counters.engine_busy.fetch_add(1, Ordering::Relaxed);
            if let Some(d) = kept {
                self.keep(st, d);
                return;
            }
        } else if signal.is_none() {
            self.keep(st, d);
            return;
        }
        let Some((owner, lost, _)) = signal else {
            return;
        };
        self.owe_resync(st, owner, lost, resync);
    }

    /// Hands the kept directives to the engine in order. Returns whether
    /// none is left.
    fn flush_pending(&self, st: &mut State) -> bool {
        if st.closed {
            return true;
        }
        while let Some(d) = st.pending.pop_front() {
            if self.engine.submit(d.clone()).is_err() {
                st.pending.push_front(d);
                return false;
            }
        }
        true
    }

    /// Keeps a directive the engine could not take, to hand over before
    /// anything else. A `Resumed` replaces a kept one of the same call, and
    /// a mute, deafen or peer volume replaces the kept one of the same call
    /// (and peer); the call's saved volumes replace every kept volume of it. A `Disconnect` drops the kept `Resumed`, mute, deafen and
    /// volumes of its call, and with a kept `Connect` of its call it is
    /// dropped too: the engine never joined that call.
    fn keep(&self, st: &mut State, d: VoiceDirective) {
        match &d {
            VoiceDirective::Disconnect { owner, .. } => {
                let owner = *owner;
                let before = st.pending.len();
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::Connect { owner: o, .. } if *o == owner),
                );
                let never_joined = st.pending.len() != before;
                st.pending.retain(|p| match p {
                    VoiceDirective::Resumed { owner: o }
                    | VoiceDirective::SetMuted { owner: o, .. }
                    | VoiceDirective::SetDeafened { owner: o, .. }
                    | VoiceDirective::SetPeerVolumes { owner: o, .. }
                    | VoiceDirective::SetPeerVolume { owner: o, .. } => *o != owner,
                    _ => true,
                });
                if never_joined {
                    return;
                }
            }
            VoiceDirective::Resumed { owner } => {
                let owner = *owner;
                st.pending
                    .retain(|p| !matches!(p, VoiceDirective::Resumed { owner: o } if *o == owner));
            }
            VoiceDirective::SetMuted { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetMuted { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetDeafened { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetDeafened { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetPeerVolumes { owner, .. } => {
                let owner = *owner;
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::SetPeerVolumes { owner: o, .. }
                        | VoiceDirective::SetPeerVolume { owner: o, .. } if *o == owner)
                });
            }
            VoiceDirective::SetPeerVolume { owner, user, .. } => {
                let (owner, user) = (*owner, *user);
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::SetPeerVolume { owner: o, user: u, .. }
                        if *o == owner && *u == user)
                });
            }
            _ => {}
        }
        st.pending.push_back(d);
        self.retry.notify_one();
    }

    /// Records call signals of `owner`'s call that were not handed over;
    /// asks for a resync unless the signal was itself one.
    fn owe_resync(&self, st: &mut State, owner: VoiceOwner, lost: bool, resync: bool) {
        if st.held != Some(owner) {
            return;
        }
        match &mut st.resync {
            Some(o) if o.owner == owner => {
                o.lost |= lost;
                // The resync that was asked for is spent when it is the one
                // refused; a signal refused before it comes is covered by it
                // (core built it after applying that signal).
                o.asked &= !resync;
            }
            _ => {
                st.resync = Some(OwedResync {
                    owner,
                    lost,
                    asked: false,
                });
            }
        }
        if resync {
            self.retry.notify_one();
        } else {
            self.ask_resync(st);
        }
    }

    /// Asks the held call's session for a resync when one is owed, not yet
    /// asked for, and no kept directive waits before it. An owed resync of
    /// a call no longer held is dropped. A full command queue leaves it to
    /// the next chance.
    fn ask_resync(&self, st: &mut State) {
        if !st.pending.is_empty() {
            return;
        }
        let Some(owed) = st.resync.as_mut().filter(|o| !o.asked) else {
            return;
        };
        if st.held != Some(owed.owner) {
            st.resync = None;
            return;
        }
        owed.asked = st
            .sessions
            .get(&owed.owner.session_id)
            .is_some_and(|s| s.gate_open && s.handle.command(SessionCommand::VoiceResync).is_ok());
        if owed.asked {
            self.counters.resyncs_asked.fetch_add(1, Ordering::Relaxed);
        } else {
            self.retry.notify_one();
        }
    }

    /// Before the engine is closed: drops what is kept for it, and nothing
    /// more is handed to it.
    pub fn close_engine(&self) {
        let mut st = self.lock();
        st.closed = true;
        st.pending.clear();
        st.resync = None;
    }

    /// Waits until something the engine refused is owed.
    pub async fn retry_wanted(&self) {
        self.retry.notified().await;
    }

    /// Resolves when an own-state frame waits for the server's budget.
    pub async fn self_frames_wanted(&self) {
        self.pace.notified().await;
    }

    /// When the next own-state frame held back by the budget may go.
    pub fn self_frames_due(&self) -> Option<Instant> {
        self.lock().self_due
    }

    /// Sends the own-state frames the budget held back, as far as it now
    /// allows (the latest mute and deafen, not every change).
    pub fn send_due_self_frames(&self) {
        let mut st = self.lock();
        st.self_due = None;
        if let Some(owner) = st.held {
            self.sync_self(&mut st, owner);
        }
        self.release(st);
    }

    /// Hands the kept directives to the engine and asks for an owed
    /// resync. Returns whether something is still owed, a resync already
    /// asked for included (the caller tries again later, backing off, so
    /// a resync the engine keeps refusing is asked for at a falling rate).
    pub fn retry_owed(&self) -> bool {
        let mut st = self.lock();
        if st.closed {
            return false;
        }
        let flushed = self.flush_pending(&mut st);
        if flushed {
            self.ask_resync(&mut st);
        }
        let owed = !flushed || st.resync.is_some();
        self.release(st);
        owed
    }

    /// Registers a session (gate open). `auth_identity` is the identity
    /// public key the session sends in `auth`, if any; `volumes` the saved
    /// ones of its server.
    pub fn register(
        &self,
        session: SessionId,
        handle: SessionHandle,
        auth_identity: Option<String>,
        volumes: ServerVolumes,
    ) {
        let mut st = self.lock();
        st.sessions.insert(
            session,
            SessionVoice {
                handle,
                gate_open: true,
                me: None,
                outstanding: None,
                ownership: CallOwnership::None,
                leave_on_teardown: false,
                server_left: None,
                leave_unsent: false,
                security: None,
                auth_identity: auth_identity.filter(|k| Auth::identity_key_is_valid(k)),
                volumes,
            },
        );
        st.changed = true;
        self.release(st);
    }

    /// Sets the E2EE identity and pins of `session` (after `auth_ok`, once
    /// the identity key is loaded). Calls joined from then on use it. The key
    /// is parsed here (outside the lock), so a corrupt keychain entry is
    /// refused before any `voice_join`.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::VoiceIdentity`].
    pub fn set_security(
        &self,
        session: SessionId,
        security: CallSecurity,
    ) -> Result<(), ClientError> {
        let public = IdentityKey::from_pkcs8(security.identity.expose_pkcs8())
            .map_err(|_| ClientError::VoiceIdentity)?
            .public()
            .to_base64();
        let mut st = self.lock();
        let s = st
            .sessions
            .get_mut(&session)
            .ok_or(ClientError::NoSession)?;
        let other_key = s.auth_identity.as_ref().is_some_and(|k| *k != public);
        let other_user = s.me.is_some_and(|me| me != security.me);
        if other_key || other_user {
            return Err(ClientError::VoiceIdentity);
        }
        s.security = Some(security);
        Ok(())
    }

    /// Mutes or unmutes the microphone: the held call at once, and every
    /// later call from its start.
    pub fn set_muted(&self, muted: bool) {
        let mut st = self.lock();
        st.muted = muted;
        if let Some(owner) = st.held {
            self.push_audio(&mut st, owner);
            self.sync_self(&mut st, owner);
        }
        self.release(st);
    }

    /// Deafens or undeafens: the held call at once, and every later call
    /// from its start.
    pub fn set_deafened(&self, deafened: bool) {
        let mut st = self.lock();
        st.deafened = deafened;
        if let Some(owner) = st.held {
            self.push_audio(&mut st, owner);
            self.sync_self(&mut st, owner);
        }
        self.release(st);
    }

    /// The mute and deafen the engine applies: the user's own, or a
    /// moderator's while one holds (the mic never opens on a lift unless the
    /// user's own mute is off).
    fn effective_audio(st: &State) -> (bool, bool) {
        let row = st.own_row.unwrap_or_default();
        (
            st.muted || row.server_muted,
            st.deafened || row.server_deafened,
        )
    }

    /// Hands the engine the held call's mute and deafen where they changed.
    fn push_audio(&self, st: &mut State, owner: VoiceOwner) {
        let (muted, deafened) = Self::effective_audio(st);
        if st.engine_audio.0 != muted {
            st.engine_audio.0 = muted;
            self.submit(st, VoiceDirective::SetMuted { owner, muted });
        }
        if st.engine_audio.1 != deafened {
            st.engine_audio.1 = deafened;
            self.submit(st, VoiceDirective::SetDeafened { owner, deafened });
        }
    }

    /// Writes the user's own mute or deafen on the held call's session.
    /// Returns whether it was queued; one the command queue has no room
    /// for is counted and left for the next restate.
    fn send_self_frame(&self, st: &State, owner: VoiceOwner, frame: VoiceFrame) -> bool {
        let sent = st
            .sessions
            .get(&owner.session_id)
            .is_some_and(|s| s.command(None, SessionCommand::VoiceFrame(frame)).is_ok());
        if !sent {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
        }
        sent
    }

    /// Brings the server's row for this user in line with the user's own
    /// mute and deafen, mute first, where what the server has (the last
    /// frame queued, else its row, else a fresh row: unmuted, undeafened)
    /// differs. A moderator's mute or deafen is not the user's to restate:
    /// the server refuses the lift, and a frame would turn the moderator's
    /// into the user's own (the current client's `muteFrame`). A frame over
    /// the server's budget waits for it; the latest value goes then.
    fn sync_self(&self, st: &mut State, owner: VoiceOwner) {
        let now = Instant::now();
        let row = st.own_row.unwrap_or_default();
        let mut due: Option<Instant> = None;
        if !row.server_muted && st.told.muted.unwrap_or(row.muted) != st.muted {
            match st.mute_budget.check(now) {
                Ok(()) => {
                    let muted = st.muted;
                    if self.send_self_frame(st, owner, VoiceFrame::Mute(VoiceMute { muted })) {
                        st.told.muted = Some(muted);
                        st.mute_budget.spend(now);
                    }
                }
                Err(at) => due = Some(at),
            }
        }
        if !row.server_deafened && st.told.deafened.unwrap_or(row.deafened) != st.deafened {
            match st.deafen_budget.check(now) {
                Ok(()) => {
                    let deafened = st.deafened;
                    if self.send_self_frame(st, owner, VoiceFrame::Deafen(VoiceDeafen { deafened }))
                    {
                        st.told.deafened = Some(deafened);
                        st.deafen_budget.spend(now);
                    }
                }
                Err(at) => due = Some(due.map_or(at, |d| d.min(at))),
            }
        }
        st.self_due = due;
        if due.is_some() {
            self.pace.notify_one();
        }
    }

    /// Records the server's row for this user when `row` is it, in the
    /// held call `owner`. A moderator's mute or deafen reaches the engine;
    /// on a lift, which also clears the row's own fields, the user's own
    /// state is restated (the current client's `enforceModeratorAudioState`).
    fn note_own_row(
        &self,
        st: &mut State,
        session: SessionId,
        owner: VoiceOwner,
        row: &VoiceStateRow,
    ) {
        let me = st.sessions.get(&session).and_then(|s| s.me);
        if me != Some(row.user_id) || row.channel_id != owner.channel {
            return;
        }
        let before = st.own_row.unwrap_or_default();
        let now = OwnRow::of(row);
        st.own_row = Some(now);
        let lifted = (before.server_muted && !now.server_muted)
            || (before.server_deafened && !now.server_deafened);
        self.push_audio(st, owner);
        if lifted {
            st.told = Told::default();
            self.sync_self(st, owner);
        }
    }

    /// Sets the playback volume of `user` on `session`'s server: the held
    /// call at once when it is that session's, and every later call on that
    /// server from its start.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn set_peer_volume(
        &self,
        session: SessionId,
        user: UserId,
        volume: PeerVolume,
    ) -> Result<(), ClientError> {
        let mut st = self.lock();
        let s = st
            .sessions
            .get_mut(&session)
            .filter(|s| s.gate_open)
            .ok_or(ClientError::NoSession)?;
        s.volumes.set(user, volume);
        if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            self.submit(
                &mut st,
                VoiceDirective::SetPeerVolume {
                    owner,
                    user,
                    volume,
                },
            );
        }
        self.release(st);
        Ok(())
    }

    /// The playback volume of `user` on `session`'s server.
    pub fn peer_volume(&self, session: SessionId, user: UserId) -> PeerVolume {
        let volumes = self
            .lock()
            .sessions
            .get(&session)
            .map(|s| s.volumes.clone());
        volumes.map_or(PeerVolume::DEFAULT, |v| v.get(user))
    }

    /// Hands the user's mute, deafen and peer volumes to the engine for
    /// `owner`'s call, right after its `Connect`: the engine starts every
    /// call muted and deafened, at full volume, until it has them.
    fn send_controls(&self, st: &mut State, owner: VoiceOwner) {
        let (muted, deafened) = Self::effective_audio(st);
        st.engine_audio = (muted, deafened);
        self.submit(st, VoiceDirective::SetMuted { owner, muted });
        self.submit(st, VoiceDirective::SetDeafened { owner, deafened });
        let volumes = st
            .sessions
            .get(&owner.session_id)
            .map(|s| s.volumes.all())
            .filter(|v| !v.is_empty());
        if let Some(volumes) = volumes {
            self.submit(st, VoiceDirective::SetPeerVolumes { owner, volumes });
        }
    }

    /// Joins `channel` on `session`. `user_initiated` only for a click. A
    /// call held anywhere is left first; a newer join replaces an
    /// outstanding one.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], [`ClientError::VoiceNotReady`] or
    /// [`ClientError::Busy`].
    pub fn join(
        &self,
        session: SessionId,
        channel: ChannelId,
        user_initiated: bool,
    ) -> Result<RequestId, ClientError> {
        let mut st = self.lock();
        let Some(s) = st.sessions.get(&session).filter(|s| s.gate_open) else {
            return Err(ClientError::NoSession);
        };
        if s.security.is_none() {
            return Err(ClientError::VoiceNotReady);
        }
        let handle = s.handle.clone();
        let held = st.held;
        let held_here = held.is_some_and(|o| o.session_id == session);
        // Room for every command this join queues on the session (the held
        // call's `voice_leave` or a pending leave, then the join) is
        // reserved before anything changes, so `Busy` leaves the call, the
        // attempt and the outstanding join as they were.
        let need = 1 + usize::from(held_here || s.leave_unsent);
        let mut room = handle.reserve(need)?;
        if let Some(owner) = held {
            // Moving between channels or sessions: the old call ends here.
            let in_room = held_here.then_some(&mut room);
            let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, None, in_room);
        }
        let result = Self::send_join(&mut st, session, channel, user_initiated, &mut room);
        self.release(st);
        result
    }

    /// Sends `voice_join` for a new attempt and makes it the outstanding
    /// join of `session`. `room` was reserved on the session for the join
    /// and a pending leave; the attempt changes only once both are queued.
    fn send_join(
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
        user_initiated: bool,
        room: &mut CommandRoom<'_>,
    ) -> Result<RequestId, ClientError> {
        let request = new_request_id();
        let s = st
            .sessions
            .get_mut(&session)
            .ok_or(ClientError::NoSession)?;
        // A pending leave goes first, or the join would be left by it.
        if s.leave_unsent && !Self::queue_leave(s, None, Some(&mut *room)) {
            return Err(ClientError::Busy);
        }
        room.send(SessionCommand::VoiceJoin {
            request,
            channel,
            user_initiated,
        })?;
        // A join supersedes a rejoin any session still expected.
        for s in st.sessions.values_mut() {
            s.server_left = None;
        }
        st.attempt = st.attempt.next();
        let attempt = st.attempt;
        if let Some(s) = st.sessions.get_mut(&session) {
            s.outstanding = Some(Outstanding {
                request,
                channel,
                attempt,
                moved: false,
            });
        }
        Ok(request)
    }

    /// Ends a held call the server no longer has (restart, move) and joins
    /// `channel` again with one ordinary `voice_join`, without a
    /// `voice_leave`.
    fn rejoin(
        &self,
        st: &mut State,
        session: SessionId,
        owner: Option<VoiceOwner>,
        channel: ChannelId,
        reason: DisconnectReason,
    ) {
        if let Some(owner) = owner {
            self.end_by_server(st, session, owner, reason, CallOwnership::None);
        }
        let Some(s) = st.sessions.get(&session) else {
            return;
        };
        let handle = s.handle.clone();
        if let Ok(mut room) = handle.reserve(1 + usize::from(s.leave_unsent)) {
            let _ = Self::send_join(st, session, channel, false, &mut room);
        }
    }

    /// The server ended the held call: tell the engine, never send
    /// `voice_leave`.
    fn end_by_server(
        &self,
        st: &mut State,
        session: SessionId,
        owner: VoiceOwner,
        reason: DisconnectReason,
        ownership: CallOwnership,
    ) {
        st.held = None;
        st.resync = None;
        st.self_due = None;
        st.attempt = st.attempt.next();
        self.submit(st, VoiceDirective::Disconnect { owner, reason });
        if let Some(s) = st.sessions.get_mut(&session) {
            s.ownership = ownership;
        }
        st.changed = true;
    }

    /// Leaves the call of `session` if it is held here. With a join still
    /// outstanding, the join is given up and `voice_leave` is sent too: the
    /// server may have joined already, and on a socket without a membership
    /// the leave does nothing. A call on another device is never left from
    /// here. Returns whether the `voice_leave` was written, when one was
    /// sent.
    pub fn leave(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        let gave_up = st
            .sessions
            .get_mut(&session)
            .and_then(|s| {
                s.server_left = None;
                s.outstanding.take()
            })
            .is_some();
        let rx = if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            let (tx, rx) = oneshot::channel();
            let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, Some(tx), None);
            Some(rx)
        } else if gave_up {
            // A token for the given-up join is now stray.
            st.attempt = st.attempt.next();
            st.sessions.get_mut(&session).map(Self::send_leave)
        } else {
            None
        };
        self.release(st);
        rx
    }

    /// Queues `voice_leave` on the session. When the command queue is
    /// full the leave stays pending (`leave_unsent`) and the receiver gets
    /// no outcome.
    fn send_leave(s: &mut SessionVoice) -> oneshot::Receiver<LeaveOutcome> {
        let (reply, rx) = oneshot::channel();
        Self::queue_leave(s, Some(reply), None);
        rx
    }

    /// Queues `voice_leave` (in `room` when one was reserved on the
    /// session), answering `reply` when given; records whether it is still
    /// to be queued. Returns whether it was queued.
    fn queue_leave(
        s: &mut SessionVoice,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
        room: Option<&mut CommandRoom<'_>>,
    ) -> bool {
        let reply = reply.unwrap_or_else(|| oneshot::channel().0);
        let queued = s
            .command(room, SessionCommand::VoiceLeave { reply })
            .is_ok();
        s.leave_unsent = !queued;
        queued
    }

    /// Ends the held call: bumps the attempt so late events cannot act on
    /// it, tells the engine, and sends `voice_leave` (answering `leave`
    /// when given). Commands to the owner's session go in `room` when one
    /// was reserved there. Returns whether the leave command was queued.
    fn end_held(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        reason: DisconnectReason,
        leave: Option<oneshot::Sender<LeaveOutcome>>,
        room: Option<&mut CommandRoom<'_>>,
    ) -> bool {
        st.held = None;
        st.resync = None;
        st.self_due = None;
        st.attempt = st.attempt.next();
        self.submit(st, VoiceDirective::Disconnect { owner, reason });
        let mut queued = false;
        if let Some(s) = st.sessions.get_mut(&owner.session_id) {
            s.ownership = CallOwnership::None;
            queued = Self::queue_leave(s, leave, room);
        }
        st.changed = true;
        queued
    }

    /// Teardown step 1 for voice: closes the session's gate; from now on
    /// its signals are dropped.
    pub fn close_gate(&self, session: SessionId) {
        let mut st = self.lock();
        if let Some(s) = st.sessions.get_mut(&session) {
            s.gate_open = false;
            s.leave_on_teardown = s.outstanding.take().is_some();
        }
        self.release(st);
    }

    /// Teardown step 2: if the call is held on `session`, send
    /// `voice_leave` over the still-open socket and leave the room. A join
    /// still outstanding when the gate closed, or a leave still pending,
    /// gets a `voice_leave` too; one that cannot be queued answers no
    /// outcome, so the caller owes it.
    pub fn teardown(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        let rx = if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            let (tx, rx) = oneshot::channel();
            let _ = self.end_held(
                &mut st,
                owner,
                DisconnectReason::SessionEnded,
                Some(tx),
                None,
            );
            Some(rx)
        } else {
            st.sessions
                .get_mut(&session)
                .filter(|s| s.leave_on_teardown || s.leave_unsent)
                .map(|s| {
                    s.leave_on_teardown = false;
                    Self::send_leave(s)
                })
        };
        self.release(st);
        rx
    }

    /// Forgets a session after teardown.
    pub fn unregister(&self, session: SessionId) {
        let mut st = self.lock();
        st.sessions.remove(&session);
        st.changed = true;
        self.release(st);
    }

    /// Checks an engine output's owner. Returns `true` when it belongs to
    /// the current call; stale outputs are counted and dropped.
    pub fn accept_output(&self, output: &VoiceOutput) -> bool {
        let mut st = self.lock();
        let ok = st.held == Some(output.owner);
        if ok {
            Self::note_media(&mut st, output);
            match &output.kind {
                VoiceOutputKind::Device(report) if report.status != DeviceStatus::Working => {
                    self.notify_user(VoiceNotice::Device(*report));
                }
                VoiceOutputKind::Error(VoiceError::Microphone) => {
                    self.notify_user(VoiceNotice::MicrophoneNotSent);
                }
                _ => {}
            }
        }
        self.release(st);
        if !ok {
            self.counters.stale_outputs.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// Records what an output of the held call says about its media.
    fn note_media(st: &mut State, output: &VoiceOutput) {
        if st.media_owner != Some(output.owner) {
            st.media_owner = Some(output.owner);
            st.media = CallMedia::default();
        }
        st.media.note(&output.kind);
    }

    /// Sends a frame of the held call to its session. Dropped (and
    /// counted) when `output` is not for the held call, breaks the
    /// protocol's limits, or finds the session's command queue full; the
    /// engine heals a lost frame by announcing again after a resume.
    pub fn send_frame(&self, output: &VoiceOutput) {
        let VoiceOutputKind::Frame(sig) = &output.kind else {
            return;
        };
        let Some(frame) = wire_frame(sig) else {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let st = self.lock();
        if st.held != Some(output.owner) {
            drop(st);
            self.counters.stale_outputs.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let sent = st
            .sessions
            .get(&output.owner.session_id)
            .is_some_and(|s| s.command(None, SessionCommand::VoiceFrame(frame)).is_ok());
        drop(st);
        if !sent {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// One signal from `session`'s core, in order.
    pub fn on_signal(&self, session: SessionId, signal: VoiceSignal) {
        // Read before the state lock: no other lock is taken under it.
        let devices =
            matches!(signal, VoiceSignal::Token { .. }).then(|| self.devices.borrow().clone());
        let mut st = self.lock();
        if !st.sessions.get(&session).is_some_and(|s| s.gate_open) {
            self.counters.gated.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if let VoiceSignal::Speaking { user, speaking } = signal {
            self.pass_speaking(&mut st, session, user, speaking);
            return;
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && s.leave_unsent
        {
            Self::queue_leave(s, None, None);
        }
        // A resync is not a later event for the one it may answer.
        if self.flush_pending(&mut st) && !matches!(signal, VoiceSignal::Resync { .. }) {
            self.ask_resync(&mut st);
        }
        self.apply_signal(&mut st, session, signal, devices.unwrap_or_default());
        self.release(st);
    }

    /// Hands a peer's own ring to the engine, or drops it: it is repeated
    /// while lit, so it neither owes a resync nor asks for one that is owed.
    fn pass_speaking(
        &self,
        st: &mut State,
        session: SessionId,
        user: UserId,
        speaking: Option<bool>,
    ) {
        let Some(owner) = st.held.filter(|o| o.session_id == session && !st.closed) else {
            return;
        };
        let signal = VoiceDirective::Signal {
            owner,
            event: VoiceInboundEvent::Speaking { user, speaking },
        };
        if self.flush_pending(st) && self.engine.submit(signal).is_err() {
            self.counters.engine_busy.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn apply_signal(
        &self,
        st: &mut State,
        session: SessionId,
        signal: VoiceSignal,
        devices: DeviceSelection,
    ) {
        let held_here = st.held.filter(|o| o.session_id == session);
        match signal {
            VoiceSignal::Token {
                channel,
                request,
                url,
                direct_url: _,
                token,
                key_holder,
            } => self.on_token(
                st,
                session,
                TokenSignal {
                    channel,
                    request,
                    url,
                    token,
                    key_holder,
                },
                devices,
            ),
            VoiceSignal::Ready {
                me,
                roster,
                after_restart,
            } => {
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.server_left = None;
                }
                if let Some(owner) = held_here
                    && !after_restart
                    && !roster
                        .iter()
                        .any(|r| r.user_id == me && r.channel_id == owner.channel)
                {
                    // The server no longer has the call.
                    self.notify_user(VoiceNotice::Disconnected {
                        session,
                        channel: owner.channel,
                        moved_to_other_device: false,
                    });
                    self.end_by_server(
                        st,
                        session,
                        owner,
                        DisconnectReason::RemovedByServer,
                        CallOwnership::None,
                    );
                    self.on_roster(st, session, Some(me), &roster, None, None);
                    return;
                }
                self.on_roster(st, session, Some(me), &roster, held_here, None);
            }
            VoiceSignal::Resync {
                roster,
                announces,
                lost,
            } => {
                let held_here = if lost {
                    self.after_lost_signals(st, session, &roster, held_here)
                } else {
                    held_here
                };
                self.on_roster(
                    st,
                    session,
                    None,
                    &roster,
                    held_here,
                    Some((&announces, lost)),
                );
            }
            VoiceSignal::Announce(a) => match held_here {
                Some(owner) => self.submit(
                    st,
                    VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Announce(peer_announce(&a)),
                    },
                ),
                None => {
                    self.counters.unheld_e2ee.fetch_add(1, Ordering::Relaxed);
                }
            },
            VoiceSignal::Offer(o) => match held_here {
                Some(owner) => self.submit(
                    st,
                    VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Offer(PeerOffer {
                            from: o.from_user_id,
                            encrypted_key: o.encrypted_key.into(),
                            iv: o.iv.into(),
                        }),
                    },
                ),
                None => {
                    self.counters.unheld_e2ee.fetch_add(1, Ordering::Relaxed);
                }
            },
            VoiceSignal::Resumed { me, after_restart } => {
                if let Some(s) = st.sessions.get_mut(&session)
                    && s.set_me(me)
                {
                    self.counters
                        .security_dropped
                        .fetch_add(1, Ordering::Relaxed);
                }
                if let Some(owner) = held_here {
                    if after_restart {
                        // The server lost the call with its restart: one
                        // ordinary voice_join brings it back.
                        self.rejoin(
                            st,
                            session,
                            Some(owner),
                            owner.channel,
                            DisconnectReason::ConnectionLost,
                        );
                        return;
                    }
                    self.submit(st, VoiceDirective::Resumed { owner });
                    // A resumed socket gets no roster: frames queued while
                    // it was down were never written, so the row is
                    // restated (the current client's `wsHandlers.ts`).
                    st.told = Told::default();
                    self.sync_self(st, owner);
                }
            }
            VoiceSignal::State(row) => {
                if let Some(owner) = held_here
                    && row.channel_id == owner.channel
                {
                    self.note_own_row(st, session, owner, &row);
                    self.submit(
                        st,
                        VoiceDirective::Signal {
                            owner,
                            event: VoiceInboundEvent::State(participant(&row)),
                        },
                    );
                }
                self.on_roster_entry(st, session, &row, held_here);
            }
            VoiceSignal::Left { channel, user } => {
                self.on_left(st, session, channel, user, held_here)
            }
            VoiceSignal::Moved { to, by, afk } => {
                // A move is a server-side leave, then a rejoin by the client.
                let left = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.server_left.take());
                let outstanding = st
                    .sessions
                    .get(&session)
                    .is_some_and(|s| s.outstanding.is_some());
                if held_here.is_some() || left.is_some() {
                    self.notify_user(VoiceNotice::Moved {
                        session,
                        to,
                        by,
                        afk,
                    });
                }
                if held_here.is_some() || left.is_some() || outstanding {
                    self.rejoin(
                        st,
                        session,
                        held_here,
                        to,
                        DisconnectReason::Other(Arc::from("moved")),
                    );
                    if let Some(o) = st
                        .sessions
                        .get_mut(&session)
                        .and_then(|s| s.outstanding.as_mut())
                    {
                        // Without a call before it, this is the user's own
                        // click on a join-to-create channel.
                        o.moved = held_here.is_some() || left.is_some();
                    }
                }
            }
            VoiceSignal::Disconnected {
                channel,
                moved_to_other_device,
            } => {
                // The `voice_leave` broadcast may have ended the call just
                // before; a join sent since cleared that.
                let left = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.server_left.take());
                let Some(of) = held_here.map(|o| o.channel).or(left) else {
                    return;
                };
                if channel.is_some_and(|c| c != of) {
                    // Late: about a call left before this one.
                    return;
                }
                self.notify_user(VoiceNotice::Disconnected {
                    session,
                    channel: of,
                    moved_to_other_device,
                });
                // Ignored for the call unless this session holds it.
                let Some(owner) = held_here else { return };
                let (reason, ownership) = if moved_to_other_device {
                    (
                        DisconnectReason::MovedToOtherDevice,
                        CallOwnership::ElsewhereOnAccount {
                            channel: channel.unwrap_or(owner.channel),
                        },
                    )
                } else {
                    (DisconnectReason::RemovedByServer, CallOwnership::None)
                };
                self.end_by_server(st, session, owner, reason, ownership);
            }
            VoiceSignal::JoinFailed { request, code } => {
                let refused = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.outstanding.take_if(|o| o.request == request));
                if let Some(out) = refused {
                    self.notify_user(VoiceNotice::JoinRefused {
                        session,
                        channel: out.channel,
                        code,
                    });
                }
            }
            _ => {}
        }
    }

    /// Call signals were dropped and this resync stands in for them: a
    /// held call the roster no longer lists ended on the server, and an
    /// outstanding join may have lost its answer, so it is given up with a
    /// `voice_leave`. Returns the call still held here.
    fn after_lost_signals(
        &self,
        st: &mut State,
        session: SessionId,
        roster: &[VoiceStateRow],
        held_here: Option<VoiceOwner>,
    ) -> Option<VoiceOwner> {
        let me = st.sessions.get(&session).and_then(|s| s.me);
        if let Some(owner) = held_here {
            let listed = roster
                .iter()
                .any(|r| Some(r.user_id) == me && r.channel_id == owner.channel);
            if listed {
                return held_here;
            }
            self.notify_user(VoiceNotice::Disconnected {
                session,
                channel: owner.channel,
                moved_to_other_device: false,
            });
            self.end_by_server(
                st,
                session,
                owner,
                DisconnectReason::RemovedByServer,
                CallOwnership::None,
            );
            return None;
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && let Some(out) = s.outstanding.take()
        {
            Self::queue_leave(s, None, None);
            st.attempt = st.attempt.next();
            self.notify_user(VoiceNotice::JoinRefused {
                session,
                channel: out.channel,
                code: None,
            });
        }
        None
    }

    fn on_left(
        &self,
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
        held_here: Option<VoiceOwner>,
    ) {
        let me = st.sessions.get(&session).and_then(|s| s.me);
        if let Some(owner) = held_here
            && channel == owner.channel
        {
            if me == Some(user) {
                // The server ended the held call.
                self.end_by_server(
                    st,
                    session,
                    owner,
                    DisconnectReason::RemovedByServer,
                    CallOwnership::None,
                );
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.server_left = Some(channel);
                }
                return;
            }
            self.submit(
                st,
                VoiceDirective::Signal {
                    owner,
                    event: VoiceInboundEvent::Left { channel, user },
                },
            );
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && s.me == Some(user)
            && s.ownership == (CallOwnership::ElsewhereOnAccount { channel })
        {
            s.ownership = CallOwnership::None;
            st.changed = true;
        }
    }

    fn on_token(
        &self,
        st: &mut State,
        session: SessionId,
        t: TokenSignal,
        devices: DeviceSelection,
    ) {
        let attempt = st.attempt;
        let holds = st.held.is_some_and(|o| o.session_id == session);
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        let matches = s.outstanding.is_some_and(|o| {
            o.attempt == attempt && t.request.map_or(o.channel == t.channel, |r| r == o.request)
        });
        let Some(out) = s.outstanding.filter(|_| matches) else {
            self.counters.stray_tokens.fetch_add(1, Ordering::Relaxed);
            if s.outstanding.is_none() && !holds {
                // The server joined for a join given up here: leave it. A
                // later join, or the held call, is never touched.
                Self::queue_leave(s, None, None);
            }
            return;
        };
        s.outstanding = None;
        let Some(security) = s.security.clone() else {
            // Unreachable: `join` requires security and `set_me` gives up
            // the outstanding join when it drops it. Never leave the server
            // holding a join nobody will use.
            Self::queue_leave(s, None, None);
            return;
        };
        let owner = VoiceOwner {
            session_id: session,
            channel: out.channel,
            join_attempt: out.attempt,
            request_id: out.request,
        };
        s.ownership = CallOwnership::HeldHere(owner);
        st.held = Some(owner);
        st.held_moved = out.moved;
        st.own_row = None;
        st.told = Told::default();
        self.submit(
            st,
            VoiceDirective::Connect {
                owner,
                url: t.url.into(),
                token: VoiceToken(t.token),
                initial_role: if t.key_holder {
                    KeyRole::Holder
                } else {
                    KeyRole::Member
                },
                devices,
                security,
            },
        );
        self.send_controls(st, owner);
        self.sync_self(st, owner);
        // A resync of core's roster records the user's row (`own_row`)
        // whichever of the token and the `voice_state` came first.
        let asked = st
            .sessions
            .get(&session)
            .is_some_and(|s| s.handle.command(SessionCommand::VoiceResync).is_ok());
        if asked {
            self.counters.resyncs_asked.fetch_add(1, Ordering::Relaxed);
        }
        st.changed = true;
    }

    fn on_roster(
        &self,
        st: &mut State,
        session: SessionId,
        me: Option<UserId>,
        roster: &[VoiceStateRow],
        held_here: Option<VoiceOwner>,
        resync: Option<(&[Arc<VoiceE2eeAnnounceIn>], bool)>,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if let Some(me) = me
            && s.set_me(me)
        {
            self.counters
                .security_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
        let Some(me) = s.me else { return };
        if let Some(owner) = held_here {
            if let Some(row) = roster
                .iter()
                .find(|r| r.user_id == me && r.channel_id == owner.channel)
            {
                // As a `voice_state`: a moderator's lift seen here also
                // restates the user's own state.
                self.note_own_row(st, session, owner, row);
                // The row as the server has it now: anything the user
                // changed while it could not be told is restated. A
                // `ready` follows a new socket, which may have lost frames
                // queued for the old one; a resync comes on the same
                // socket, behind the frames already queued, so those stay
                // what the server has.
                if resync.is_none() {
                    st.told = Told::default();
                }
                self.sync_self(st, owner);
            }
            let participants: Vec<VoiceParticipant> = roster
                .iter()
                .filter(|r| r.channel_id == owner.channel)
                .map(participant)
                .collect();
            let event = match resync {
                Some((announces, lost)) => {
                    // This resync carries every signal the engine refused
                    // for the call: core built it after applying them.
                    let owed = st
                        .resync
                        .take_if(|o| o.owner == owner)
                        .is_some_and(|o| o.lost);
                    VoiceInboundEvent::Resync {
                        channel: owner.channel,
                        announces: announces
                            .iter()
                            .filter(|a| participants.iter().any(|p| p.user == a.user_id))
                            .map(|a| peer_announce(a))
                            .collect(),
                        participants,
                        lost: lost || owed,
                    }
                }
                None => VoiceInboundEvent::Roster {
                    channel: owner.channel,
                    participants,
                },
            };
            self.submit(st, VoiceDirective::Signal { owner, event });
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
        st.changed = true;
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
        st.changed = true;
    }
}
