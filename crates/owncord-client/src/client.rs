//! The `Client` facade and its `ClientHandle` (section 3, 3.5, 3.6).
//!
//! Tasks owned here: one voice router per session (core -> orchestrator)
//! and one engine-output router per client. Sessions own their own tasks
//! (`ServerSession`). Every task is joined before the step that follows it.
//! Locks: `Inner::sessions` and `Inner::barriers` are `std::sync::Mutex`es
//! held only to insert, remove or look up an entry, never across `.await`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_core::{
    ConnectionState, Connector, DeltaGroup, DeltaKind, HistorySource, LeaveOutcome, RestHistory,
    Rev, SendTicket, ServerSession, SessionConfig, SessionHandle, SessionParams, SharedAccumulator,
    SystemClock, TransportConnector, VisiblePanes, WallClock,
};
use owncord_proto::{ChannelId, RequestId, SessionId};
use owncord_transport::Transport;
use owncord_voice_api::{CallOwnership, VoiceEngine, VoiceOutputReceiver};
use secrecy::SecretString;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::ClientError;
use crate::settings::SettingsStore;
use crate::voice::{OwnershipMap, VoiceOrchestrator};

/// Capacity of core -> orchestrator signals per session (section 3.3).
pub const VOICE_SIGNAL_QUEUE: usize = 256;

/// Deadlines of teardown and shutdown (sections 3.5 and 3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientTimings {
    /// Step 2: the final `voice_leave` (2 s).
    pub voice: Duration,
    /// Step 3: graceful close of the session (2 s).
    pub session: Duration,
    /// How long `connect` waits for the UI to acknowledge the previous
    /// session's `SessionEnded` barrier (5 s).
    pub barrier: Duration,
}

impl Default for ClientTimings {
    fn default() -> Self {
        Self {
            voice: Duration::from_secs(2),
            session: Duration::from_secs(2),
            barrier: Duration::from_secs(5),
        }
    }
}

/// What to connect to.
pub struct ConnectParams {
    /// The (server, account) profile key: one live session per profile.
    pub profile: String,
    /// The session token.
    pub token: SecretString,
    /// The socket factory.
    pub connector: Arc<dyn Connector>,
    /// History over REST.
    pub history: Arc<dyn HistorySource>,
    /// Session timings.
    pub config: SessionConfig,
    /// The wall clock.
    pub clock: Arc<dyn WallClock>,
    /// This device's voice identity key, when one exists.
    pub identity_public_key: Option<String>,
    /// The first sign-in on this profile (first-auth deadlines apply).
    pub first_sign_in: bool,
    /// A `voice_leave` owed from the last run of this profile.
    pub leave_owed: bool,
}

impl std::fmt::Debug for ConnectParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectParams")
            .field("profile", &self.profile)
            .field("first_sign_in", &self.first_sign_in)
            .field("leave_owed", &self.leave_owed)
            .finish_non_exhaustive()
    }
}

impl ConnectParams {
    /// Production parameters over a pinned transport.
    pub fn over_transport(profile: String, transport: Arc<Transport>, token: SecretString) -> Self {
        Self {
            profile,
            history: Arc::new(RestHistory::new(Arc::clone(&transport), token.clone())),
            connector: Arc::new(TransportConnector::new(transport)),
            token,
            config: SessionConfig::default(),
            clock: Arc::new(SystemClock),
            identity_public_key: None,
            first_sign_in: false,
            leave_owed: false,
        }
    }
}

/// Which teardown (section 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeardownKind {
    /// Switching servers: caches stay.
    SwitchServer,
    /// Signing out: caches, keychain entries and the outbox go.
    SignOut,
    /// Forgetting the server: as sign-out.
    Forget,
}

/// What a teardown found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TeardownReport {
    /// A `voice_leave` could not be sent: record it on the profile so the
    /// next session sends it after `auth_ok`.
    pub leave_owed: bool,
    /// A deadline passed and tasks were aborted (then joined).
    pub aborted: bool,
}

struct Entry {
    profile: String,
    session: ServerSession,
    router: JoinHandle<()>,
}

struct Inner {
    deltas: Arc<SharedAccumulator>,
    voice: Arc<VoiceOrchestrator>,
    engine: Arc<dyn VoiceEngine>,
    settings: Arc<SettingsStore>,
    panes: watch::Sender<VisiblePanes>,
    timings: ClientTimings,
    root: CancellationToken,
    sessions: Mutex<HashMap<SessionId, Entry>>,
    /// Profile -> session whose `SessionEnded` the UI has not acknowledged.
    barriers: Mutex<HashMap<String, SessionId>>,
    barrier_acked: Notify,
    next_session: AtomicU64,
    shutting_down: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Critical sections only insert, remove or read map entries.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The client. Dropping it aborts its output router; call
/// [`ClientHandle::shutdown`] first for an orderly exit.
pub struct Client {
    handle: ClientHandle,
    output_router: JoinHandle<()>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.output_router.abort();
    }
}

/// Commands to the client. Cheap to clone; methods never block.
#[derive(Clone)]
pub struct ClientHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ClientHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientHandle").finish_non_exhaustive()
    }
}

impl Client {
    /// Starts a client on the current tokio runtime. `wake` runs after
    /// every delta push (the bridge's pump wake); it must not block.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoRuntime`] outside a tokio runtime.
    pub fn start(
        engine: Arc<dyn VoiceEngine>,
        outputs: VoiceOutputReceiver,
        timings: ClientTimings,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, ClientError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| ClientError::NoRuntime)?;
        let settings = Arc::new(SettingsStore::new());
        let voice = Arc::new(VoiceOrchestrator::new(
            Arc::clone(&engine),
            settings.subscribe_voice(),
        ));
        let root = CancellationToken::new();
        let inner = Arc::new(Inner {
            deltas: Arc::new(SharedAccumulator::new(wake)),
            voice: Arc::clone(&voice),
            engine,
            settings,
            panes: watch::Sender::new(VisiblePanes::default()),
            timings,
            root: root.clone(),
            sessions: Mutex::new(HashMap::new()),
            barriers: Mutex::new(HashMap::new()),
            barrier_acked: Notify::new(),
            next_session: AtomicU64::new(1),
            shutting_down: AtomicBool::new(false),
        });
        let output_router = rt.spawn(route_outputs(voice, outputs, root));
        Ok(Self {
            handle: ClientHandle { inner },
            output_router,
        })
    }

    /// A command handle.
    pub fn handle(&self) -> ClientHandle {
        self.handle.clone()
    }
}

/// Engine outputs: owner-checked; step 1 routes no frames yet (voice lane).
async fn route_outputs(
    voice: Arc<VoiceOrchestrator>,
    mut outputs: VoiceOutputReceiver,
    stop: CancellationToken,
) {
    loop {
        // Cancel safety: `cancelled` and `VoiceOutputReceiver::recv`
        // (mpsc::Receiver::recv) are both cancel-safe.
        tokio::select! {
            () = stop.cancelled() => return,
            out = outputs.recv() => match out {
                Some(o) => {
                    let _accepted = voice.accept_output(&o);
                }
                None => return,
            },
        }
    }
}

/// Core -> orchestrator for one session, in order. Ends when the session
/// task drops its sender.
async fn route_signals(
    voice: Arc<VoiceOrchestrator>,
    session: SessionId,
    mut rx: mpsc::Receiver<owncord_core::VoiceSignal>,
) {
    while let Some(sig) = rx.recv().await {
        voice.on_signal(session, sig);
    }
}

impl ClientHandle {
    /// The delta accumulator the UI pump drains.
    pub fn deltas(&self) -> Arc<SharedAccumulator> {
        Arc::clone(&self.inner.deltas)
    }

    /// The settings store.
    pub fn settings(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.inner.settings)
    }

    /// The voice orchestrator (diagnostics and tests).
    pub fn voice(&self) -> Arc<VoiceOrchestrator> {
        Arc::clone(&self.inner.voice)
    }

    /// Follows call ownership of every session.
    pub fn call_ownership(&self) -> watch::Receiver<OwnershipMap> {
        self.inner.voice.subscribe()
    }

    /// Call ownership of `session`.
    pub fn ownership(&self, session: SessionId) -> CallOwnership {
        self.inner.voice.ownership(session)
    }

    fn session_handle(&self, session: SessionId) -> Result<SessionHandle, ClientError> {
        lock(&self.inner.sessions)
            .get(&session)
            .map(|e| e.session.handle())
            .ok_or(ClientError::NoSession)
    }

    /// The connection state of `session`.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn connection_state(
        &self,
        session: SessionId,
    ) -> Result<watch::Receiver<ConnectionState>, ClientError> {
        Ok(self.session_handle(session)?.state())
    }

    /// The session's command handle (diagnostics, counters).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn session(&self, session: SessionId) -> Result<SessionHandle, ClientError> {
        self.session_handle(session)
    }

    /// Starts a session. Waits (bounded) until the UI acknowledged the
    /// `SessionEnded` barrier of the profile's previous session.
    ///
    /// # Errors
    ///
    /// [`ClientError::BarrierPending`] or [`ClientError::ShuttingDown`].
    pub async fn connect(&self, params: ConnectParams) -> Result<SessionId, ClientError> {
        let inner = &self.inner;
        let wait = async {
            loop {
                let notified = inner.barrier_acked.notified();
                if !lock(&inner.barriers).contains_key(&params.profile) {
                    return;
                }
                notified.await;
            }
        };
        tokio::time::timeout(inner.timings.barrier, wait)
            .await
            .map_err(|_| ClientError::BarrierPending)?;
        if inner.shutting_down.load(Ordering::SeqCst) {
            return Err(ClientError::ShuttingDown);
        }
        let raw = inner.next_session.fetch_add(1, Ordering::SeqCst);
        let id = SessionId::new(raw).ok_or(ClientError::ShuttingDown)?;
        let (voice_tx, voice_rx) = mpsc::channel(VOICE_SIGNAL_QUEUE);
        let session = ServerSession::spawn(SessionParams {
            session_id: id,
            token: params.token,
            identity_public_key: params.identity_public_key,
            config: params.config,
            connector: params.connector,
            history: params.history,
            clock: params.clock,
            sink: Arc::clone(&inner.deltas) as _,
            voice: voice_tx,
            panes: inner.panes.subscribe(),
            first_sign_in: params.first_sign_in,
            leave_owed: params.leave_owed,
            rng_seed: None,
            parent: inner.root.clone(),
        });
        inner.voice.register(id, session.handle());
        let router = tokio::spawn(route_signals(Arc::clone(&inner.voice), id, voice_rx));
        lock(&inner.sessions).insert(
            id,
            Entry {
                profile: params.profile,
                session,
                router,
            },
        );
        Ok(id)
    }

    /// Publishes what the user sees (section 4.7). Latest value wins.
    pub fn navigate(&self, panes: VisiblePanes) {
        self.inner.panes.send_replace(panes);
    }

    /// Sends a chat message through the session's outbox.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        content: String,
    ) -> Result<SendTicket, ClientError> {
        Ok(self
            .session_handle(session)?
            .send_message(channel, content)?)
    }

    /// Joins voice because the user clicked (`user_initiated: true`).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn join_voice(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<RequestId, ClientError> {
        self.inner.voice.join(session, channel, true)
    }

    /// Leaves the call if it is held on `session`.
    pub fn leave_voice(&self, session: SessionId) {
        let _ = self.inner.voice.leave(session);
    }

    /// The UI pump applied the `SessionEnded` barrier of `session`.
    pub fn ack_session_ended(&self, session: SessionId) {
        lock(&self.inner.barriers).retain(|_, s| *s != session);
        self.inner.barrier_acked.notify_waiters();
    }

    /// Ordered teardown of one session (section 3.5).
    pub async fn teardown(&self, session: SessionId, kind: TeardownKind) -> TeardownReport {
        let inner = &self.inner;
        // 1. Gate (synchronous): nothing more flows to voice or the UI.
        let Some(entry) = lock(&inner.sessions).remove(&session) else {
            return TeardownReport::default();
        };
        inner.deltas.close_gate(session);
        inner.voice.close_gate(session);
        entry.session.begin_teardown();
        let mut report = TeardownReport::default();

        // 2. Voice (bounded): leave over the still-open socket, or owe it.
        if let Some(rx) = inner.voice.teardown(session) {
            match tokio::time::timeout(inner.timings.voice, rx).await {
                Ok(Ok(LeaveOutcome::Sent)) => {}
                Ok(Ok(LeaveOutcome::Owed) | Err(_)) | Err(_) => report.leave_owed = true,
            }
        }

        // 3. Session (bounded): graceful close, then every task joined.
        let exit = entry.session.finish(inner.timings.session).await;
        report.leave_owed |= exit.leave_owed;
        report.aborted |= exit.aborted;
        let mut router = entry.router;
        if tokio::time::timeout(inner.timings.session, &mut router)
            .await
            .is_err()
        {
            router.abort();
            let _ = router.await;
            report.aborted = true;
        }

        // 4. Domain: the barrier; the next session of this profile waits
        // for the UI to acknowledge it.
        inner.voice.unregister(session);
        lock(&inner.barriers).insert(entry.profile, session);
        let _ = owncord_core::DeltaSink::push(
            inner.deltas.as_ref(),
            DeltaGroup::new(session, Rev::default(), vec![DeltaKind::SessionEnded]),
        );

        // 5. Cache: step 1 keeps no cache, keychain entry or persisted
        // outbox yet; their lanes add the deletion here.
        let _ = kind;
        report
    }

    /// Process shutdown steps 2 and 4 (section 3.6): every session torn
    /// down in parallel, then the voice engine closed and joined, then the
    /// root token. The persist writer and the runtime are the caller's
    /// (bridge) steps.
    pub async fn shutdown(&self) -> TeardownReport {
        let inner = &self.inner;
        inner.shutting_down.store(true, Ordering::SeqCst);
        let ids: Vec<SessionId> = lock(&inner.sessions).keys().copied().collect();
        let mut set = tokio::task::JoinSet::new();
        for id in ids {
            let h = self.clone();
            set.spawn(async move { h.teardown(id, TeardownKind::SwitchServer).await });
        }
        let mut report = TeardownReport::default();
        while let Some(r) = set.join_next().await {
            match r {
                Ok(t) => {
                    report.leave_owed |= t.leave_owed;
                    report.aborted |= t.aborted;
                }
                Err(_) => report.aborted = true,
            }
        }
        inner.engine.close().await;
        inner.root.cancel();
        report
    }
}
