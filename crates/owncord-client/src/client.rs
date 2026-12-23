//! The `Client` facade and its `ClientHandle` (section 3, 3.5, 3.6).
//!
//! Tasks owned here: one voice router per session (core -> orchestrator)
//! and one engine-output router per client. Sessions own their own tasks
//! (`ServerSession`). Every task is joined before the step that follows it.
//! Teardown steps 2-5 run as their own task once step 1 has run, so a
//! dropped caller never leaves a profile's barrier without its
//! `SessionEnded`.
//! Locks: `Inner::registry` (live sessions and unacknowledged barriers) is
//! one `std::sync::Mutex`, held only to check, insert, remove or look up
//! entries, never across `.await`; a session leaves the registry and its
//! profile's barrier is set in the same critical section. The session's
//! entry in the voice engine's [`ServerMap`] is added and removed in the
//! same sections (its lock is taken under the registry's, never the
//! reverse).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use owncord_core::ThreadQuery;
use owncord_core::actions::{ActionOutcome, MessageAction};
use owncord_core::presence::PresenceChange;
use owncord_core::threads::ThreadAction;
use owncord_core::{
    AssetSource, ConnectionState, Connector, DeltaGroup, DeltaKind, DmPrivacy, DmSource, GroupDmOp,
    HistorySource, LeaveOutcome, NoAssets, NoDms, NoPrivacy, NoProfile, NoSearch, NoUploads,
    PrivacyCall, PrivacyReply, PrivacySource, ProfileChanges, ProfileSource, ReplyTo,
    RequestDecision, RestAssets, RestDms, RestHistory, RestPrivacy, RestProfile, RestSearch,
    RestUploads, Rev, SearchFailure, SearchRequest, SearchSource, SendTicket, ServerSession,
    SessionCommand, SessionConfig, SessionHandle, SessionParams, SharedAccumulator, SystemClock,
    TransportConnector, UploadSource, VisiblePanes, WallClock, Warm, WindowKey, new_request_id,
};
use owncord_persist::{AppPaths, BlobCache};
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{
    ChannelId, ClientMessageId, DmRequestId, MessageId, RequestId, SessionId, UserId,
};
use owncord_transport::{
    Broker, Failure, ImageRef, MediaKind, MediaReply, ServerAddr, Transport, TransportError,
};
use owncord_voice_api::{
    AudioProcessing, CallOwnership, CallSecurity, DeviceSelection, EngineBusy, PeerVolume,
    VideoSettings, VoiceDirective, VoiceEngine, VoiceOutputKind, VoiceOutputReceiver,
};
use secrecy::SecretString;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::alert_queue::AlertQueue;
use crate::connection_test::{ConnectionTest, MicrophoneProbe, ServerChecks, SessionServer};
use crate::error::{ClientError, DmError, PrivacyError, ProfileEditError, check_profile};
use crate::event_log::{CallTrouble, Event, EventLog};
use crate::flow::Live;
use crate::peer_volumes::{PeerSound, PeerVolumeStore, ServerVolumes};
use crate::servers::ServerMap;
use crate::settings::SettingsStore;
use crate::signin::SignOutApi;
use crate::unsent::{SavedDraft, UnsentStore};
use crate::uploads::Uploads;
use crate::voice::{OwnershipMap, VoiceNotice, VoiceOrchestrator};
use crate::voice_identity::{IdentityError, LoadedIdentity, PeerPinStore, load_identity};
use crate::voice_trust::{self, KeyChange, TrustedKey};

/// The answer of [`ClientHandle::load_pins`]: the pinned messages as rows.
pub type PinsReply =
    oneshot::Receiver<Result<Vec<Arc<owncord_core::MessageRow>>, owncord_core::ApiError>>;

/// The answer of [`ClientHandle::load_message`]: the message as a row, `None`
/// when it is not there.
pub type MessageReply =
    oneshot::Receiver<Result<Option<Arc<owncord_core::MessageRow>>, owncord_core::ApiError>>;

/// The answer of [`ClientHandle::load_reaction_users`]: who reacted.
pub type ReactionUsersReply =
    oneshot::Receiver<Result<Vec<owncord_proto::payloads::ReactionUser>, owncord_core::ApiError>>;

/// The answer of [`ClientHandle::load_threads`]: one page of threads.
pub type ThreadsReceiver =
    oneshot::Receiver<Result<owncord_proto::payloads::ThreadPage, owncord_core::ApiError>>;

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
    /// Step 4 of a sign-out or forget: the logout call (2 s).
    pub logout: Duration,
    /// Process shutdown step 2 as a whole: every teardown, then the voice
    /// engine closed and joined (3 s, section 3.6).
    pub shutdown: Duration,
    /// The part of [`ClientTimings::shutdown`] kept for closing the voice
    /// engine (1 s); teardowns get the rest.
    pub engine_close: Duration,
    /// How long `connect` waits for the voice identity key so the session's
    /// `auth` carries it (2 s, D-59); a slower keychain lets the session
    /// start without it, and the key still sets the call security when it
    /// lands.
    pub identity: Duration,
}

impl Default for ClientTimings {
    fn default() -> Self {
        Self {
            voice: Duration::from_secs(2),
            session: Duration::from_secs(2),
            barrier: Duration::from_secs(5),
            logout: Duration::from_secs(2),
            shutdown: Duration::from_secs(3),
            engine_close: Duration::from_secs(1),
            identity: Duration::from_secs(2),
        }
    }
}

/// What sign-out and forget remove for one (server, account) (section 3.5
/// step 4, KEY-6).
pub struct AccountData {
    /// The server's logout endpoint.
    pub api: Arc<dyn SignOutApi>,
    /// The keychain that holds the account's entries.
    pub keychain: Keychain,
    /// The account's user id.
    pub user: UserId,
    /// The server key of the keychain entries (punycode host, optional
    /// `:port`).
    pub host: String,
    /// The account's directories (`AppPaths::account_dirs`).
    pub dirs: Vec<PathBuf>,
    /// The account's blob cache directory (inside a cache directory of
    /// `dirs`); `None` keeps no pictures on disk.
    pub blobs: Option<PathBuf>,
    /// The account's warm-start file, closed before the directories go.
    pub warm: Option<crate::warm::WarmFile>,
}

impl std::fmt::Debug for AccountData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountData")
            .field("user", &self.user)
            .finish_non_exhaustive()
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
    /// The DM routes ([`NoDms`] over a bare connector).
    pub dms: Arc<dyn DmSource>,
    /// The custom emoji and sticker lists ([`NoAssets`] over a bare
    /// connector).
    pub assets: Arc<dyn AssetSource>,
    /// The warm start (D-194); `None` keeps nothing on disk.
    pub warm: Option<Warm>,
    /// Message search over REST.
    pub search: Arc<dyn SearchSource>,
    /// The profile route ([`NoProfile`] over a bare connector).
    pub profile_source: Arc<dyn ProfileSource>,
    /// The privacy routes ([`NoPrivacy`] over a bare connector).
    pub privacy_source: Arc<dyn PrivacySource>,
    /// The upload routes ([`NoUploads`] over a bare connector).
    pub uploads: Arc<dyn UploadSource>,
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
    /// What sign-out and forget remove; `None` keeps nothing to remove.
    pub account: Option<AccountData>,
    /// The server the session signs in to, for the voice engine's URL
    /// checks ([`ServerMap`]); `None` for an in-process connector, whose
    /// calls then fail to connect.
    pub server: Option<ServerAddr>,
    /// The transport pictures and files are fetched with
    /// ([`ClientHandle::media_fetch`]); `None` fetches none.
    pub media: Option<Arc<Transport>>,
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
    /// Parameters over any socket factory and history source, with the
    /// system clock and default session timings (in-process servers in
    /// measurements and examples).
    pub fn over_connector(
        profile: String,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        token: SecretString,
    ) -> Self {
        Self {
            profile,
            token,
            connector,
            history,
            dms: Arc::new(NoDms),
            assets: Arc::new(NoAssets),
            warm: None,
            search: Arc::new(NoSearch),
            profile_source: Arc::new(NoProfile),
            privacy_source: Arc::new(NoPrivacy),
            uploads: Arc::new(NoUploads),
            config: SessionConfig::default(),
            clock: Arc::new(SystemClock),
            identity_public_key: None,
            first_sign_in: false,
            leave_owed: false,
            account: None,
            server: None,
            media: None,
        }
    }

    /// Production parameters over a pinned transport.
    pub fn over_transport(profile: String, transport: Arc<Transport>, token: SecretString) -> Self {
        Self {
            profile,
            server: Some(transport.addr().clone()),
            media: Some(Arc::clone(&transport)),
            history: Arc::new(RestHistory::new(Arc::clone(&transport), token.clone())),
            dms: Arc::new(RestDms::new(Arc::clone(&transport), token.clone())),
            assets: Arc::new(RestAssets::new(Arc::clone(&transport), token.clone())),
            warm: None,
            search: Arc::new(RestSearch::new(Arc::clone(&transport), token.clone())),
            profile_source: Arc::new(RestProfile::new(Arc::clone(&transport), token.clone())),
            privacy_source: Arc::new(RestPrivacy::new(Arc::clone(&transport), token.clone())),
            uploads: Arc::new(RestUploads::new(Arc::clone(&transport), token.clone())),
            connector: Arc::new(TransportConnector::new(transport)),
            token,
            config: SessionConfig::default(),
            clock: Arc::new(SystemClock),
            identity_public_key: None,
            first_sign_in: false,
            leave_owed: false,
            account: None,
        }
    }
}

impl ConnectParams {
    /// The same parameters with message search served by `search`.
    #[must_use]
    pub fn with_search(mut self, search: Arc<dyn SearchSource>) -> Self {
        self.search = search;
        self
    }

    /// The same parameters with the profile route served by `profile_source`.
    #[must_use]
    pub fn with_profile_source(mut self, profile_source: Arc<dyn ProfileSource>) -> Self {
        self.profile_source = profile_source;
        self
    }

    /// The same parameters with the privacy routes served by
    /// `privacy_source`.
    #[must_use]
    pub fn with_privacy_source(mut self, privacy_source: Arc<dyn PrivacySource>) -> Self {
        self.privacy_source = privacy_source;
        self
    }
}

/// Which teardown (section 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeardownKind {
    /// Switching servers: caches stay.
    SwitchServer,
    /// Signing out: the account's token, remembered password and outbox key
    /// leave the keychain and its directories are removed, then the server
    /// is asked to end the sign-in. The identity key stays, so signing in
    /// again keeps the voice identity.
    SignOut,
    /// Forgetting the server: as sign-out, and the identity key goes too.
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
    /// The logout call failed or timed out (the local data is removed
    /// anyway).
    pub logout_failed: bool,
    /// A keychain entry or directory could not be removed.
    pub cleanup_failed: bool,
}

struct Entry {
    profile: String,
    session: ServerSession,
    router: JoinHandle<()>,
    token: SecretString,
    account: Option<AccountData>,
    media: Option<Arc<Transport>>,
    search: Arc<dyn SearchSource>,
    blobs: Option<Arc<BlobCache>>,
    unsent: Option<UnsentStore>,
    identity: Option<Arc<IdentitySource>>,
}

#[derive(Default)]
struct Registry {
    sessions: HashMap<SessionId, Entry>,
    /// Profile -> session whose `SessionEnded` the UI has not acknowledged.
    /// Set when teardown starts, in the same critical section that removes
    /// the session.
    barriers: HashMap<String, SessionId>,
    /// Profiles whose last session could not send its `voice_leave`.
    owed_leaves: HashSet<String>,
    /// What each live session signed in as; [`ClientHandle::teardown`]
    /// drops it.
    sign_ins: HashMap<SessionId, Live>,
}

impl Registry {
    fn profile_busy(&self, profile: &str) -> bool {
        self.barriers.contains_key(profile) || self.sessions.values().any(|e| e.profile == profile)
    }
}

/// Shows what the microphone hears ([`ClientHandle::watch_microphone`]);
/// dropping the last one closes a microphone no call uses.
#[must_use = "dropping it stops watching"]
pub struct MicWatch {
    inner: Arc<Inner>,
}

impl MicWatch {
    /// The loudest level since the last reading; `None` while the
    /// microphone is not open. Quick: made for a timer on the UI thread.
    pub fn level(&self) -> Option<owncord_voice_api::MicLevel> {
        self.inner.engine.mic_level()
    }
}

impl std::fmt::Debug for MicWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicWatch").finish_non_exhaustive()
    }
}

impl Drop for MicWatch {
    fn drop(&mut self) {
        self.inner
            .mic_watchers
            .send_modify(|n| *n = n.saturating_sub(1));
    }
}

struct Inner {
    /// The runtime the client started on.
    runtime: tokio::runtime::Handle,
    deltas: Arc<SharedAccumulator>,
    alerts: Arc<AlertQueue>,
    voice: Arc<VoiceOrchestrator>,
    engine: Arc<dyn VoiceEngine>,
    settings: Arc<SettingsStore>,
    /// How many [`MicWatch`]es live.
    mic_watchers: watch::Sender<usize>,
    panes: watch::Sender<VisiblePanes>,
    timings: ClientTimings,
    root: CancellationToken,
    registry: Mutex<Registry>,
    barrier_acked: Notify,
    next_session: AtomicU64,
    shutting_down: AtomicBool,
    /// Teardowns still running: counted in the registry section that
    /// removes the session, so shutdown always sees a session or its
    /// teardown.
    teardowns: AtomicUsize,
    teardown_done: Notify,
    /// Peer pins for voice; until set, no call gets security.
    peer_pins: Mutex<Option<Arc<PeerPinStore>>>,
    /// The DM calls being started, that have not rung yet.
    calling: Mutex<std::collections::HashSet<(SessionId, ChannelId)>>,
    /// The saved call volumes; for this run only until set.
    peer_volumes: Mutex<Arc<PeerVolumeStore>>,
    /// The diagnostic event log; in memory and off until the app sets one.
    events: Arc<OnceLock<Arc<EventLog>>>,
    /// The server of every session in `registry`, for the voice engine.
    servers: Arc<ServerMap>,
    /// Content from other sites (D-159): one partition per session in
    /// `registry`, opened and ended with its entry.
    broker: Arc<Broker>,
    /// The files of unsent messages; a session enters and leaves with its
    /// entry in `registry`, whose lock is taken first.
    uploads: Uploads,
    /// Tests: runs right after a teardown's registry section.
    #[cfg(test)]
    after_removal: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// Counts a running teardown task; dropping it (the task ended, or was
/// dropped with the runtime) wakes shutdown.
struct Running(Arc<Inner>);

impl Running {
    fn new(inner: &Arc<Inner>) -> Self {
        inner.teardowns.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(inner))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.teardowns.fetch_sub(1, Ordering::SeqCst);
        self.0.teardown_done.notify_waiters();
    }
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
    engine_retry: JoinHandle<()>,
    voice_timers: JoinHandle<()>,
    audio_settings: JoinHandle<()>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.output_router.abort();
        self.engine_retry.abort();
        self.voice_timers.abort();
        self.audio_settings.abort();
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
        Self::start_with_servers(engine, outputs, timings, ServerMap::new(), wake)
    }

    /// As [`Client::start`], keeping the server of each live session in
    /// `servers`, the map the voice engine was built with (D-59).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoRuntime`] outside a tokio runtime.
    pub fn start_with_servers(
        engine: Arc<dyn VoiceEngine>,
        outputs: VoiceOutputReceiver,
        timings: ClientTimings,
        servers: Arc<ServerMap>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, ClientError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| ClientError::NoRuntime)?;
        let settings = Arc::new(SettingsStore::new());
        let voice = Arc::new(VoiceOrchestrator::new(
            Arc::clone(&engine),
            settings.subscribe_voice(),
        ));
        let root = CancellationToken::new();
        let wake = Arc::new(wake);
        let alerts_wake = Arc::clone(&wake);
        let events = Arc::new(OnceLock::new());
        let inner = Arc::new(Inner {
            runtime: rt.clone(),
            deltas: Arc::new(SharedAccumulator::new(move || wake())),
            alerts: Arc::new(AlertQueue::new(move || alerts_wake())),
            voice: Arc::clone(&voice),
            engine,
            settings,
            mic_watchers: watch::Sender::new(0),
            panes: watch::Sender::new(VisiblePanes::default()),
            timings,
            root: root.clone(),
            registry: Mutex::new(Registry::default()),
            barrier_acked: Notify::new(),
            next_session: AtomicU64::new(1),
            shutting_down: AtomicBool::new(false),
            teardowns: AtomicUsize::new(0),
            teardown_done: Notify::new(),
            calling: Mutex::default(),
            peer_pins: Mutex::new(None),
            peer_volumes: Mutex::default(),
            events: Arc::clone(&events),
            servers,
            broker: Arc::new(Broker::new()),
            uploads: Uploads::new(rt.clone()),
            #[cfg(test)]
            after_removal: Mutex::new(None),
        });
        let engine_retry = rt.spawn(retry_engine(Arc::clone(&voice), root.clone()));
        let voice_timers = rt.spawn(run_voice_timers(Arc::clone(&voice), root.clone()));
        let audio_settings = rt.spawn(follow_voice_settings(
            Arc::clone(&inner.engine),
            inner.settings.subscribe_voice(),
            inner.settings.subscribe_processing(),
            inner.settings.subscribe_video(),
            inner.mic_watchers.subscribe(),
            root.clone(),
        ));
        let output_router = rt.spawn(route_outputs(voice, outputs, events, root));
        // The first parse compiles the markup patterns (G-282): not on the
        // first message.
        drop(rt.spawn_blocking(owncord_core::warm_markup));
        Ok(Self {
            handle: ClientHandle { inner },
            output_router,
            engine_retry,
            voice_timers,
            audio_settings,
        })
    }

    /// A command handle.
    pub fn handle(&self) -> ClientHandle {
        self.handle.clone()
    }
}

/// First wait of [`retry_engine`] after something the engine refused.
const ENGINE_RETRY_FIRST: Duration = Duration::from_millis(50);
/// Longest wait of [`retry_engine`] while the engine stays full.
const ENGINE_RETRY_MAX: Duration = Duration::from_secs(1);

/// Hands the engine what it refused while it was full: woken when
/// something is owed, then tries again after 50 ms, doubling up to 1 s,
/// until nothing is owed.
async fn retry_engine(voice: Arc<VoiceOrchestrator>, stop: CancellationToken) {
    loop {
        // Cancel safety: `cancelled` and `Notify::notified` lose nothing.
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            () = voice.retry_wanted() => {}
        }
        let mut wait = ENGINE_RETRY_FIRST;
        loop {
            // Cancel safety: `cancelled` and `sleep` lose nothing.
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
            if !voice.retry_owed() {
                break;
            }
            wait = (wait * 2).min(ENGINE_RETRY_MAX);
        }
    }
}

/// Runs the voice orchestrator's timers: own mute and deafen frames the
/// server's budget held back, token refreshes, joins nobody answered.
async fn run_voice_timers(voice: Arc<VoiceOrchestrator>, stop: CancellationToken) {
    loop {
        let next = voice.next_timer();
        let due = async {
            match next {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        // Cancel safety: `cancelled`, `Notify::notified` and `sleep_until`
        // lose nothing.
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            () = voice.timers_changed() => {}
            () = due => voice.run_timers(),
        }
    }
}

/// Hands the engine every change of the voice devices, the audio processing,
/// how video is sent and whether the microphone is watched, so they apply in
/// a running call. An engine starts with the defaults of all of these; a new
/// call brings its devices with it.
async fn follow_voice_settings(
    engine: Arc<dyn VoiceEngine>,
    mut devices: watch::Receiver<DeviceSelection>,
    mut processing: watch::Receiver<AudioProcessing>,
    mut video: watch::Receiver<VideoSettings>,
    mut mic_watchers: watch::Receiver<usize>,
    stop: CancellationToken,
) {
    let mut told_devices = DeviceSelection::default();
    let mut told_processing = AudioProcessing::default();
    let mut told_video = VideoSettings::default();
    let mut told_watch = false;
    loop {
        let (d, p) = (
            devices.borrow_and_update().clone(),
            *processing.borrow_and_update(),
        );
        let mut busy = false;
        if d != told_devices {
            match engine.submit(VoiceDirective::SetDevices(d.clone())) {
                Ok(()) => told_devices = d,
                Err(EngineBusy) => busy = true,
            }
        }
        if p != told_processing {
            match engine.submit(VoiceDirective::SetProcessing(p)) {
                Ok(()) => told_processing = p,
                Err(EngineBusy) => busy = true,
            }
        }
        let v = *video.borrow_and_update();
        if v != told_video {
            match engine.submit(VoiceDirective::SetVideo(v)) {
                Ok(()) => told_video = v,
                Err(EngineBusy) => busy = true,
            }
        }
        // After the devices, so that it opens on the chosen one.
        let watched = *mic_watchers.borrow_and_update() > 0;
        if watched != told_watch {
            match engine.submit(VoiceDirective::WatchMicrophone(watched)) {
                Ok(()) => told_watch = watched,
                Err(EngineBusy) => busy = true,
            }
        }
        // Cancel safety: `cancelled`, `watch::Receiver::changed` and `sleep`
        // lose nothing.
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            r = devices.changed() => if r.is_err() { return },
            r = processing.changed() => if r.is_err() { return },
            r = video.changed() => if r.is_err() { return },
            r = mic_watchers.changed() => if r.is_err() { return },
            () = tokio::time::sleep(ENGINE_RETRY_MAX), if busy => {}
        }
    }
}

/// Engine outputs: owner-checked; frames of the held call go to its
/// session, and what the outputs say about the held call's media reaches
/// the UI through the call status.
async fn route_outputs(
    voice: Arc<VoiceOrchestrator>,
    mut outputs: VoiceOutputReceiver,
    events: Arc<OnceLock<Arc<EventLog>>>,
    stop: CancellationToken,
) {
    loop {
        // Cancel safety: `cancelled` and `VoiceOutputReceiver::recv`
        // (mpsc::Receiver::recv) are both cancel-safe.
        tokio::select! {
            () = stop.cancelled() => return,
            out = outputs.recv() => match out {
                Some(o) => {
                    if matches!(o.kind, VoiceOutputKind::Frame(_)) {
                        voice.send_frame(&o);
                    } else {
                        let accepted = voice.accept_output(&o);
                        if let (true, Some(events)) = (accepted, events.get()) {
                            note_output(events, &o.kind);
                        }
                    }
                }
                None => return,
            },
        }
    }
}

/// Trouble in the call and with its devices, for the event log.
fn note_output(events: &EventLog, kind: &VoiceOutputKind) {
    match kind {
        VoiceOutputKind::Device(report) => {
            events.record(Event::device(report.kind, report.status));
        }
        VoiceOutputKind::Error(e) => events.record(Event::Trouble {
            what: CallTrouble::of(e),
        }),
        _ => {}
    }
}

/// Where a session's voice identity key comes from, kept for the session's
/// life so that a failed load can be tried again.
struct IdentitySource {
    user: UserId,
    host: String,
    keychain: Keychain,
    pins: Arc<PeerPinStore>,
    load: Mutex<LoadState>,
}

struct LoadState {
    running: bool,
    /// What the last finished load ran into.
    failed: Option<IdentityError>,
}

impl IdentitySource {
    async fn load(&self) -> Result<LoadedIdentity, IdentityError> {
        load_identity(&self.keychain, self.user, &self.host).await
    }

    /// Sets the session's call security from a load's result. On failure
    /// joins stay refused.
    fn set(
        &self,
        voice: &VoiceOrchestrator,
        session: SessionId,
        result: Result<LoadedIdentity, IdentityError>,
    ) {
        *lock(&self.load) = LoadState {
            running: false,
            failed: result.as_ref().err().copied(),
        };
        match result {
            Ok(identity) => {
                let security = CallSecurity {
                    me: self.user,
                    identity: identity.secret,
                    pins: self.pins.book(&self.host),
                };
                if let Err(e) = voice.set_security(session, security) {
                    tracing::warn!(error = %e, "voice identity not accepted");
                }
            }
            Err(e) => tracing::warn!(error = %e, "voice identity unavailable; voice stays off"),
        }
    }
}

/// A session's first voice identity key load and how far it got.
struct IdentityLoad {
    source: Arc<IdentitySource>,
    key: IdentityKeyState,
}

enum IdentityKeyState {
    /// Loaded before the session started; `auth` carries its public key.
    Ready(Result<LoadedIdentity, IdentityError>),
    /// Still loading when the session had to start.
    Later(JoinHandle<Result<LoadedIdentity, IdentityError>>),
}

impl IdentityLoad {
    /// Sets the session's call security once the key is there: at once
    /// when it was loaded before the session started, else from a task of
    /// its own, which the client's root token ends. On failure joins stay
    /// refused.
    fn finish(self, voice: Arc<VoiceOrchestrator>, session: SessionId, stop: CancellationToken) {
        let Self { source, key } = self;
        match key {
            IdentityKeyState::Ready(result) => source.set(&voice, session, result),
            IdentityKeyState::Later(mut load) => {
                tokio::spawn(async move {
                    // Cancel safety: `cancelled` loses nothing, and the load
                    // is aborted when the client stops first.
                    tokio::select! {
                        () = stop.cancelled() => load.abort(),
                        joined = &mut load => {
                            let result = joined.unwrap_or(Err(IdentityError::Keychain));
                            source.set(&voice, session, result);
                        }
                    }
                });
            }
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

    /// The alert inputs the UI drains after each pump turn.
    pub fn alerts(&self) -> Arc<AlertQueue> {
        Arc::clone(&self.inner.alerts)
    }

    /// The settings store.
    pub fn settings(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.inner.settings)
    }

    /// The audio devices the OS offers now. Asks the OS: call it off the
    /// UI thread.
    pub fn audio_devices(&self) -> Vec<owncord_voice_api::DeviceInfo> {
        self.inner.engine.devices()
    }

    /// Opens or closes the microphone for push-to-talk, in this call and
    /// later ones; a mute stays a mute. Takes effect at once. Any thread.
    pub fn set_talk(&self, gate: owncord_voice_api::TalkGate) {
        self.inner.engine.set_talk(gate);
    }

    /// Keeps the microphone open for its level until the result is dropped,
    /// in a call or not. Nothing is sent, and in a muted call the
    /// microphone stays closed.
    pub fn watch_microphone(&self) -> MicWatch {
        self.inner.mic_watchers.send_modify(|n| *n += 1);
        MicWatch {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Removes the pictures kept on disk: those of the live sessions, whose
    /// caches stay open, and those of every other account under `paths`.
    /// Pictures already on screen stay in memory. Reports whether every
    /// file went. Blocking file I/O: call it off the UI thread.
    pub fn clear_image_cache(&self, paths: Option<&AppPaths>) -> bool {
        let live: Vec<Arc<BlobCache>> = lock(&self.inner.registry)
            .sessions
            .values()
            .filter_map(|e| e.blobs.clone())
            .collect();
        let mut all = true;
        for blobs in &live {
            all &= blobs.clear();
        }
        if let Some(paths) = paths {
            // Every folder, also a live one: its cache may have closed since.
            all &= owncord_persist::clear_blob_folders(paths);
        }
        all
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

    /// Follows the call status (the voice panel, UI-11).
    pub fn call_status(&self) -> watch::Receiver<crate::voice::CallStatus> {
        self.inner.voice.subscribe_call()
    }

    /// Whether `session` still runs. `false` from the first step of its
    /// teardown on, before its call ends and long before `SessionEnded`.
    pub fn has_session(&self, session: SessionId) -> bool {
        lock(&self.inner.registry).sessions.contains_key(&session)
    }

    /// Notes what `session` signed in as, until it is taken or torn down.
    pub(crate) fn note_sign_in(&self, session: SessionId, live: Live) {
        lock(&self.inner.registry).sign_ins.insert(session, live);
    }

    /// What `session` signed in as; `None` once it is not live.
    pub(crate) fn sign_in_of(&self, session: SessionId) -> Option<Live> {
        lock(&self.inner.registry).sign_ins.get(&session).cloned()
    }

    /// [`Self::sign_in_of`], once: whoever gets it ends the session.
    pub(crate) fn take_sign_in(&self, session: SessionId) -> Option<Live> {
        lock(&self.inner.registry).sign_ins.remove(&session)
    }

    /// Takes every live sign-in of the saved server `key`, oldest first.
    pub(crate) fn take_sign_ins_for(&self, key: &str) -> Vec<SessionId> {
        let mut reg = lock(&self.inner.registry);
        let mut sessions: Vec<SessionId> = (reg.sign_ins.iter())
            .filter(|(_, l)| l.key == key)
            .map(|(id, _)| *id)
            .collect();
        sessions.sort_unstable_by_key(|s| s.get());
        for session in &sessions {
            reg.sign_ins.remove(session);
        }
        sessions
    }

    /// How many sign-ins are live (tests).
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn live_sign_ins(&self) -> usize {
        lock(&self.inner.registry).sign_ins.len()
    }

    fn session_handle(&self, session: SessionId) -> Result<SessionHandle, ClientError> {
        lock(&self.inner.registry)
            .sessions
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
    /// [`ClientError::BarrierPending`], [`ClientError::ProfileLive`] when a
    /// session of the profile is live, or [`ClientError::ShuttingDown`].
    pub async fn connect(&self, mut params: ConnectParams) -> Result<SessionId, ClientError> {
        let inner = &self.inner;
        let wait = async {
            loop {
                let notified = inner.barrier_acked.notified();
                if !lock(&inner.registry).barriers.contains_key(&params.profile) {
                    return;
                }
                notified.await;
            }
        };
        tokio::time::timeout(inner.timings.barrier, wait)
            .await
            .map_err(|_| ClientError::BarrierPending)?;
        let (identity, unsent) = tokio::join!(
            self.load_identity_for(&mut params.identity_public_key, params.account.as_ref()),
            self.open_unsent(params.account.as_ref()),
        );
        let blob_dir = params.account.as_ref().and_then(|a| a.blobs.clone());
        let (voice_tx, voice_rx) = mpsc::channel(VOICE_SIGNAL_QUEUE);
        let id = {
            // Checked and inserted in one critical section: two connects of
            // one profile cannot both pass.
            let mut reg = lock(&inner.registry);
            if inner.shutting_down.load(Ordering::SeqCst) {
                return Err(ClientError::ShuttingDown);
            }
            if reg.barriers.contains_key(&params.profile) {
                return Err(ClientError::BarrierPending);
            }
            if reg.profile_busy(&params.profile) {
                return Err(ClientError::ProfileLive);
            }
            params.leave_owed |= reg.owed_leaves.remove(&params.profile);
            let raw = inner.next_session.fetch_add(1, Ordering::SeqCst);
            let id = SessionId::new(raw).ok_or(ClientError::ShuttingDown)?;
            let session = ServerSession::spawn(SessionParams {
                session_id: id,
                token: params.token.clone(),
                identity_public_key: params.identity_public_key.clone(),
                config: params.config,
                connector: params.connector,
                history: params.history,
                dms: params.dms,
                assets: params.assets,
                profile_source: params.profile_source,
                privacy_source: params.privacy_source,
                warm: params.warm,
                unsent: unsent.as_ref().map(UnsentStore::for_session),
                clock: Arc::clone(&params.clock),
                sink: Arc::clone(&inner.deltas) as _,
                alerts: Some(Arc::clone(&inner.alerts) as _),
                voice: voice_tx,
                panes: inner.panes.subscribe(),
                first_sign_in: params.first_sign_in,
                leave_owed: params.leave_owed,
                rng_seed: None,
                parent: inner.root.clone(),
            });
            // Registered and routed before the entry is visible, so a
            // teardown always finds both. Lock order: registry, then the
            // orchestrator's state (never the reverse).
            let volumes = params
                .server
                .as_ref()
                .map_or_else(ServerVolumes::in_memory, |s| {
                    lock(&inner.peer_volumes).server(s.key().as_str())
                });
            inner
                .voice
                .register(id, session.handle(), params.identity_public_key, volumes);
            let router = tokio::spawn(route_signals(Arc::clone(&inner.voice), id, voice_rx));
            if let Some(server) = params.server {
                // Visible to the engine before any join can name the session.
                inner.servers.insert(id, server);
            }
            inner.broker.open_partition(&partition(id));
            inner
                .uploads
                .open_session(session.handle(), params.uploads, params.clock);
            reg.sessions.insert(
                id,
                Entry {
                    profile: params.profile,
                    session,
                    router,
                    token: params.token,
                    account: params.account,
                    media: params.media,
                    search: params.search,
                    blobs: None,
                    unsent,
                    identity: identity.as_ref().map(|i| Arc::clone(&i.source)),
                },
            );
            if let Some(identity) = identity {
                // Joins answer `VoiceNotReady` until the security is set.
                identity.finish(Arc::clone(&inner.voice), id, inner.root.clone());
            }
            id
        };
        // Opened only once the session holds its profile, so a refused
        // connect never touches a folder a sign-out may be removing. A
        // session torn down meanwhile is gone from the registry and gets
        // no cache.
        if let Some(blobs) = open_blobs(blob_dir).await {
            let mut reg = lock(&inner.registry);
            if let Some(entry) = reg.sessions.get_mut(&id) {
                entry.blobs = Some(blobs);
            }
        }
        Ok(id)
    }

    /// The fetch seam for an [`ImageStore`](crate::images::ImageStore):
    /// media GETs of a live session with its transport and token, as
    /// automatic image loads. A session that ended or has no transport
    /// answers [`TransportError::Closed`](owncord_transport::TransportError).
    pub fn media_fetch(&self) -> Arc<dyn crate::images::MediaFetch> {
        Arc::new(SessionMedia {
            inner: Arc::downgrade(&self.inner),
        })
    }

    /// The save seam for downloads the user asks for: the file streams with
    /// the session's transport and token to the chosen path. A session that
    /// ended or has no transport fails with
    /// [`SaveError::NoSession`](crate::downloads::SaveError).
    pub fn file_saver(&self) -> Arc<dyn crate::downloads::FileSaver> {
        Arc::new(SessionMedia {
            inner: Arc::downgrade(&self.inner),
        })
    }

    /// The files of unsent messages and the messages waiting for them.
    pub fn uploads(&self) -> Uploads {
        self.inner.uploads.clone()
    }

    /// The fetch seam for audio clips in messages: the whole file with the
    /// session's transport and token, as an automatic audio load.
    pub fn clip_fetch(&self) -> Arc<dyn crate::clips::ClipFetch> {
        Arc::new(SessionMedia {
            inner: Arc::downgrade(&self.inner),
        })
    }

    /// The security calls of `session`'s account; `None` when it ended or
    /// has no transport. The calls outlive the session.
    pub fn account(
        &self,
        session: SessionId,
        hooks: Arc<dyn crate::account::AccountHooks>,
    ) -> Option<crate::account::Account> {
        let reg = lock(&self.inner.registry);
        let entry = reg.sessions.get(&session)?;
        Some(crate::account::Account::new(
            Arc::clone(entry.media.as_ref()?),
            entry.token.clone(),
            hooks,
        ))
    }

    /// The calls about `session`'s own files; `None` as for
    /// [`Self::account`].
    pub fn my_uploads(&self, session: SessionId) -> Option<crate::my_uploads::MyUploads> {
        let reg = lock(&self.inner.registry);
        let entry = reg.sessions.get(&session)?;
        Some(crate::my_uploads::MyUploads::new(
            Arc::clone(entry.media.as_ref()?),
            entry.token.clone(),
        ))
    }

    /// Opens the account's kept unsent text, waiting at most
    /// [`ClientTimings::identity`] for the keychain; without it the session
    /// runs and keeps nothing.
    async fn open_unsent(&self, account: Option<&AccountData>) -> Option<UnsentStore> {
        let account = account?;
        let folder = account.warm.clone()?;
        let open = UnsentStore::open(folder, &account.keychain, account.user, &account.host);
        match tokio::time::timeout(self.inner.timings.identity, open).await {
            Ok(store) => store,
            Err(_) => {
                tracing::warn!("the keychain is slow; unsent messages are not kept this time");
                None
            }
        }
    }

    /// Loads the voice identity key of `params`' account when the peer pin
    /// store is set, waiting at most [`ClientTimings::identity`] so the
    /// session's `auth` carries the public key (E2E-3); a load still
    /// running then goes on in its own task.
    async fn load_identity_for(
        &self,
        public_key: &mut Option<String>,
        account: Option<&AccountData>,
    ) -> Option<IdentityLoad> {
        let account = account?;
        let pins = lock(&self.inner.peer_pins).clone()?;
        let source = Arc::new(IdentitySource {
            user: account.user,
            host: account.host.clone(),
            keychain: account.keychain.clone(),
            pins,
            load: Mutex::new(LoadState {
                running: true,
                failed: None,
            }),
        });
        let loading = Arc::clone(&source);
        let mut load = tokio::spawn(async move { loading.load().await });
        let key = match tokio::time::timeout(self.inner.timings.identity, &mut load).await {
            Ok(joined) => {
                let result = joined.unwrap_or(Err(IdentityError::Keychain));
                if let Ok(identity) = &result {
                    public_key.get_or_insert_with(|| identity.public.clone());
                }
                IdentityKeyState::Ready(result)
            }
            Err(_) => {
                tracing::info!("voice identity key still loading; signing in without it");
                IdentityKeyState::Later(load)
            }
        };
        Some(IdentityLoad { source, key })
    }

    /// The peer pin store every session's calls use (the app opens it at
    /// start). Sessions connected before it is set get no call security.
    pub fn set_peer_pins(&self, pins: Arc<PeerPinStore>) {
        *lock(&self.inner.peer_pins) = Some(pins);
    }

    /// Sets the saved call volumes that sessions connected from now on use;
    /// call it once at start.
    pub fn set_peer_volumes(&self, volumes: Arc<PeerVolumeStore>) {
        *lock(&self.inner.peer_volumes) = volumes;
    }

    /// Sets the diagnostic event log; call it once at start.
    pub fn set_event_log(&self, events: Arc<EventLog>) {
        let _ = self.inner.events.set(events);
    }

    /// The diagnostic event log.
    #[must_use]
    pub fn event_log(&self) -> Arc<EventLog> {
        Arc::clone(
            self.inner
                .events
                .get_or_init(|| Arc::new(EventLog::new(None))),
        )
    }

    /// Every live session's connection, oldest first.
    #[must_use]
    pub fn links(&self) -> Vec<(SessionId, ConnectionState)> {
        let mut all: Vec<_> = lock(&self.inner.registry)
            .sessions
            .iter()
            .map(|(id, entry)| (*id, entry.session.handle().state().borrow().clone()))
            .collect();
        all.sort_by_key(|(id, _)| *id);
        all
    }

    /// The joins of DM calls being started (see `calls`).
    pub(crate) fn calling(
        &self,
    ) -> MutexGuard<'_, std::collections::HashSet<(SessionId, ChannelId)>> {
        lock(&self.inner.calling)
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

    /// Sends a chat message replying to `to` (the reply bar's target).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        content: String,
        to: ReplyTo,
    ) -> Result<SendTicket, ClientError> {
        Ok(self
            .session_handle(session)?
            .send_reply(channel, content, Some(to))?)
    }

    /// Keeps `draft` as the text left in the message box of `channel`,
    /// across restarts too; an empty one drops it. Written behind.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn keep_draft(
        &self,
        session: SessionId,
        channel: ChannelId,
        draft: SavedDraft,
    ) -> Result<(), ClientError> {
        let reg = lock(&self.inner.registry);
        let entry = reg.sessions.get(&session).ok_or(ClientError::NoSession)?;
        if let Some(unsent) = &entry.unsent {
            unsent.set_draft(channel, draft);
        }
        Ok(())
    }

    /// The drafts kept for the account of `session`.
    pub fn drafts(&self, session: SessionId) -> Vec<(ChannelId, SavedDraft)> {
        lock(&self.inner.registry)
            .sessions
            .get(&session)
            .and_then(|e| e.unsent.as_ref())
            .map(UnsentStore::drafts)
            .unwrap_or_default()
    }

    /// Sends the failed message `id` again under the same id. Its row turns
    /// pending at once; while offline it waits for the connection.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn retry_message(
        &self,
        session: SessionId,
        id: ClientMessageId,
    ) -> Result<(), ClientError> {
        let (reply, _) = oneshot::channel();
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Retry { id, reply })?)
    }

    /// Drops the failed message `id`; its row goes.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn discard_message(
        &self,
        session: SessionId,
        id: ClientMessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Discard { id })?)
    }

    /// The viewer types in `channel`: the others see it, at most one signal
    /// per channel every 3 s. Nothing is sent while offline.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn typing(&self, session: SessionId, channel: ChannelId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Typing { channel })?)
    }

    /// Reads `session`'s message requests again after a read that failed;
    /// the deltas say how it went.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn read_requests(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::ReadRequests)?)
    }

    /// Marks `channels` as read without opening them (channels, DMs or
    /// threads); asked for while offline, the marks go out once connected.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_read(
        &self,
        session: SessionId,
        channels: Vec<ChannelId>,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::MarkRead { channels })?)
    }

    /// Edits, deletes, reacts to or pins `message` in `channel`. The
    /// receiver answers once the server applied or refused it (see
    /// [`owncord_core::actions`]); a reaction shows at once.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?.command(SessionCommand::Act {
            request: new_request_id(),
            channel,
            message,
            action,
            reply,
        })?;
        Ok(rx)
    }

    /// Creates, changes, deletes or follows a thread. The receiver answers
    /// once the server applied or refused it; the thread itself arrives as
    /// `DeltaKind::ThreadsChanged` (on a refused create because the
    /// message already has a thread, that thread is read and arrives too).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn thread_action(
        &self,
        session: SessionId,
        action: ThreadAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::ThreadAct {
                request: new_request_id(),
                action,
                reply,
            })?;
        Ok(rx)
    }

    /// Pins or unpins a channel or DM in the viewer's sidebar. The receiver
    /// answers once the server applied or refused it; the new list arrives
    /// as `DeltaKind::SidebarPinsChanged`, before that answer.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::SetSidebarPin {
                request: new_request_id(),
                channel,
                pinned,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads a page of `channel`'s threads (open or archived, newest
    /// activity first); they also join the known set.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_threads(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: ThreadQuery,
    ) -> Result<ThreadsReceiver, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadThreads {
                channel,
                query,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads `thread` alone, so it joins the known threads. The answer says
    /// whether it did, or why not.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
    ) -> Result<oneshot::Receiver<owncord_core::JumpLanding>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadThread { thread, reply })?;
        Ok(rx)
    }

    /// Reads the pins of `channel`, most recently pinned first.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_pins(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<PinsReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadPins { channel, reply })?;
        Ok(rx)
    }

    /// Reads `message` of `channel` alone (a thread's starter).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<MessageReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadMessage {
                channel,
                message,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads who reacted to `message` with `emoji`, oldest first, at most
    /// 100 (the reaction tooltip, UI-27).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_reaction_users(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<ReactionUsersReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadReactionUsers {
                channel,
                message,
                emoji: emoji.to_owned(),
                reply,
            })?;
        Ok(rx)
    }

    /// Whether the server answers a sign of life on `session`'s live
    /// connection within `wait`.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub async fn ping(&self, session: SessionId, wait: Duration) -> Result<bool, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::Ping { reply })?;
        Ok(matches!(tokio::time::timeout(wait, rx).await, Ok(Ok(()))))
    }

    /// The connection test (UI-43) of `session`'s server; without one the
    /// steps about the server and the account say so. `microphone` is left
    /// out when the user did not want it opened.
    pub fn connection_test(
        &self,
        session: Option<SessionId>,
        microphone: Option<Arc<dyn MicrophoneProbe>>,
    ) -> ConnectionTest {
        let server = session.and_then(|session| {
            let reg = lock(&self.inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some(Arc::new(SessionServer {
                client: self.clone(),
                session,
                transport: Arc::clone(entry.media.as_ref()?),
                token: entry.token.clone(),
            }) as Arc<dyn ServerChecks>)
        });
        ConnectionTest::new(
            server,
            microphone,
            self.call_status(),
            self.settings().voice().input,
        )
    }

    /// Sets the viewer's own status in `session` (`None` keeps the one in
    /// force) and, when `custom_status` is `Some`, its custom status line
    /// (`""` clears it). Changes wait for the server's one-per-10-s budget;
    /// the viewer's member row shows the new status at once, the line once
    /// the server's `presence` comes back (UI-14).
    /// [`UserStatus::Offline`] is not a choice and is ignored.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn set_presence(
        &self,
        session: SessionId,
        status: Option<UserStatus>,
        custom_status: Option<String>,
    ) -> Result<(), ClientError> {
        let status = status.filter(|s| *s != UserStatus::Offline);
        if status.is_none() && custom_status.is_none() {
            return Ok(());
        }
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::SetPresence(PresenceChange {
                status,
                custom_status,
            }))?)
    }

    /// Reports whether the user is away (no input for the auto-idle delay)
    /// to every session: there an Online becomes an automatic Idle, and only
    /// that Idle becomes Online again. Idempotent, so the app reports on
    /// every idle poll; a session not ready yet or with a full command
    /// queue takes the next report.
    pub fn set_away(&self, away: bool) {
        let handles: Vec<SessionHandle> = lock(&self.inner.registry)
            .sessions
            .values()
            .map(|e| e.session.handle())
            .collect();
        for h in handles {
            let _ = h.command(SessionCommand::Away(away));
        }
    }

    /// Retry now: a session waiting to reconnect dials at once, a connected
    /// one probes its socket (section 4.5). An announced restart or
    /// `SERVER_BUSY` wait is kept.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn retry_now(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::NetworkUp)?)
    }

    /// The user answered the certificate question of `session`
    /// ([`ConnectionState::Paused`]): it dials again. A certificate that is
    /// still not pinned pauses it again.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn resume_after_certificate(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::ResumeAfterCert)?)
    }

    /// Marks every channel of `session`'s server as read; DMs keep their
    /// counters. The server hears it a few channels a second.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_server_read(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::MarkServerRead)?)
    }

    /// Opens (or creates) the 1:1 DM with `user` in `session`. Answers once
    /// the session's DM list holds it (a `DmsChanged` delta went out first).
    ///
    /// # Errors
    ///
    /// [`DmError`]: the session is gone or busy, or the server refused.
    pub async fn open_dm(&self, session: SessionId, user: UserId) -> Result<ChannelId, DmError> {
        let rx = self
            .session_handle(session)?
            .open_dm(user)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    /// Closes a 1:1 DM or leaves a group in `session`. The DM leaves the
    /// list when the server confirms.
    ///
    /// # Errors
    ///
    /// As [`Client::open_dm`].
    pub async fn close_dm(&self, session: SessionId, channel: ChannelId) -> Result<(), DmError> {
        let rx = self
            .session_handle(session)?
            .close_dm(channel)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    /// Creates a group DM of the viewer and 2 to 9 `recipients` in `session`
    /// (`name` may be `""`). Answers the new group once the DM list holds
    /// it (a `DmsChanged` delta went out first).
    ///
    /// # Errors
    ///
    /// As [`Client::open_dm`], and [`DmError::Rejected`] for a count or name
    /// the server refuses.
    pub async fn create_group_dm(
        &self,
        session: SessionId,
        recipients: Vec<UserId>,
        name: String,
    ) -> Result<ChannelId, DmError> {
        self.group_dm(session, GroupDmOp::Create { recipients, name })
            .await
    }

    /// Sets or (with `""`) clears a group's name. Any member may.
    ///
    /// # Errors
    ///
    /// As [`Client::create_group_dm`].
    pub async fn rename_group_dm(
        &self,
        session: SessionId,
        channel: ChannelId,
        name: String,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::Rename { channel, name })
            .await
            .map(drop)
    }

    /// Adds people to a group (up to 10 members in all).
    ///
    /// # Errors
    ///
    /// As [`Client::create_group_dm`]; [`DmError::Full`] when the group would
    /// pass 10 members.
    pub async fn add_group_members(
        &self,
        session: SessionId,
        channel: ChannelId,
        users: Vec<UserId>,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::AddMembers { channel, users })
            .await
            .map(drop)
    }

    /// Removes a member from a group. Owner only ([`DmError::Refused`]
    /// otherwise); to leave, use [`Client::close_dm`].
    ///
    /// # Errors
    ///
    /// As [`Client::create_group_dm`].
    pub async fn remove_group_member(
        &self,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::RemoveMember { channel, user })
            .await
            .map(drop)
    }

    /// Hands a group to another member. Owner only.
    ///
    /// # Errors
    ///
    /// As [`Client::remove_group_member`].
    pub async fn transfer_group_owner(
        &self,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::TransferOwner { channel, user })
            .await
            .map(drop)
    }

    /// Removes a group's icon. Any member may.
    ///
    /// # Errors
    ///
    /// As [`Client::create_group_dm`].
    pub async fn remove_group_icon(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::RemoveIcon { channel })
            .await
            .map(drop)
    }

    /// Accepts a waiting message request in `session`: the sender is
    /// trusted and the conversation opens. Answers the DM once the
    /// session's DM list holds it (the request left the list first, in the
    /// same group of deltas).
    ///
    /// # Errors
    ///
    /// [`DmError::Stale`] when the request is no longer waiting (the list
    /// is read again); otherwise as [`Client::open_dm`], including when the
    /// accept went through but the DM list could not be read after it (the
    /// request has left; the DM arrives with its frame or the next `ready`).
    pub async fn accept_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<ChannelId, DmError> {
        self.decide_dm_request(session, request, RequestDecision::Accept)
            .await?
            .ok_or(DmError::Failed)
    }

    /// Ignores a waiting message request: it leaves the inbox and nothing
    /// else changes. The sender cannot tell.
    ///
    /// # Errors
    ///
    /// As [`Client::accept_dm_request`].
    pub async fn ignore_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Ignore)
            .await
            .map(drop)
    }

    /// Deletes a waiting message request (the same as ignore for the
    /// server; the held message stays in the channel).
    ///
    /// # Errors
    ///
    /// As [`Client::accept_dm_request`].
    pub async fn delete_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Delete)
            .await
            .map(drop)
    }

    /// Blocks the sender of a waiting message request and drops the
    /// request. The session reads its block list again after it, so a block
    /// that failed half way is seen there, not guessed here.
    ///
    /// # Errors
    ///
    /// As [`Client::accept_dm_request`].
    pub async fn block_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Block)
            .await
            .map(drop)
    }

    async fn decide_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        decision: RequestDecision,
    ) -> Result<Option<ChannelId>, DmError> {
        let rx = self
            .session_handle(session)?
            .decide_request(request, decision)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => result.map_err(DmError::from_request),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    async fn group_dm(&self, session: SessionId, op: GroupDmOp) -> Result<ChannelId, DmError> {
        let rx = self
            .session_handle(session)?
            .group_dm(op)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    /// Saves the signed-in user's display name, about text and banner
    /// colour in `session` over REST. A field left `None` stays as it is;
    /// an empty string clears it. Every field is checked first
    /// ([`owncord_text::profile_input`]) and the whole save is refused,
    /// with no request, when any is wrong. The username sent is the
    /// user's own, never changed. Answers when the server has; the new
    /// values reach the member row through its `user_update`.
    ///
    /// # Errors
    ///
    /// [`ProfileEditError`]: a field is invalid, the session is gone or
    /// busy or has no member row for the user yet, or the server refused.
    pub async fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
    ) -> Result<(), ProfileEditError> {
        let changes = check_profile(changes)?;
        if changes.is_empty() {
            return Ok(());
        }
        let rx = self
            .session_handle(session)?
            .update_profile(changes)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(ProfileEditError::Client(ClientError::NoSession)),
        }
    }

    /// One privacy call on `session`'s server.
    async fn privacy_call(
        &self,
        session: SessionId,
        call: PrivacyCall,
    ) -> Result<PrivacyReply, PrivacyError> {
        let rx = self
            .session_handle(session)?
            .privacy(call)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(PrivacyError::Client(ClientError::NoSession)),
        }
    }

    /// Reads the signed-in user's direct message switches from the server
    /// of `session` (`GET /users/me/privacy`). The server owns the values;
    /// nothing is cached here.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn dm_privacy(&self, session: SessionId) -> Result<DmPrivacy, PrivacyError> {
        match self
            .privacy_call(session, PrivacyCall::GetDmPrivacy)
            .await?
        {
            PrivacyReply::DmPrivacy(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// Replaces both direct message switches (`PUT /users/me/privacy`) and
    /// returns the values the server stored. Ten saves a minute.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
    ) -> Result<DmPrivacy, PrivacyError> {
        match self
            .privacy_call(session, PrivacyCall::SetDmPrivacy(value))
            .await?
        {
            PrivacyReply::DmPrivacy(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// The users the signed-in user has blocked (`GET /blocks`), in the
    /// server's order. Names come from the member list.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn blocked_users(&self, session: SessionId) -> Result<Vec<UserId>, PrivacyError> {
        match self.privacy_call(session, PrivacyCall::ListBlocks).await? {
            PrivacyReply::Blocks(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// Blocks `user` (`PUT /blocks/{id}`). Blocking someone already blocked
    /// succeeds. When this answers, the session's block list
    /// ([`owncord_core::DeltaKind::BlocksChanged`]) holds them.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn block(&self, session: SessionId, user: UserId) -> Result<(), PrivacyError> {
        self.privacy_call(session, PrivacyCall::Block(user))
            .await
            .map(|_| ())
    }

    /// Unblocks `user` (`DELETE /blocks/{id}`). Unblocking someone who is
    /// not blocked succeeds.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn unblock(&self, session: SessionId, user: UserId) -> Result<(), PrivacyError> {
        self.privacy_call(session, PrivacyCall::Unblock(user))
            .await
            .map(|_| ())
    }

    /// Reads one page of older history into `window` (section 4.8).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_older(&self, session: SessionId, window: WindowKey) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::LoadOlder { window })?)
    }

    /// Reads one page of newer history into a `window` that is detached
    /// from the live tail.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_newer(&self, session: SessionId, window: WindowKey) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::LoadNewer { window })?)
    }

    /// The reader is at the live edge of `window`: loaded history is trimmed
    /// back to the live size.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn release_history(
        &self,
        session: SessionId,
        window: WindowKey,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::ReleaseHistory { window })?)
    }

    /// Shows the newest messages of `window`: a detached window is replaced
    /// by the newest page.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn jump_to_present(
        &self,
        session: SessionId,
        window: WindowKey,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::JumpToPresent { window })?)
    }

    /// The reader saw `channel` up to `message` while scrolling through its
    /// unread messages: it is read that far. Reaching the end needs no call,
    /// the panes ([`navigate`](Self::navigate)) say so.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_seen(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: owncord_proto::MessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Seen { channel, message })?)
    }

    /// Searches `session`'s server for messages: one page of hits. The
    /// request runs outside the session (no deltas); a session that ends
    /// meanwhile still answers.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] at once; the future fails with a
    /// [`SearchFailure`]. A request refused as a bad query while it named
    /// a time zone is sent once more without the zone.
    pub fn search(
        &self,
        session: SessionId,
        request: SearchRequest,
    ) -> Result<
        impl Future<Output = Result<owncord_proto::payloads::SearchPage, SearchFailure>>
        + Send
        + 'static,
        ClientError,
    > {
        let source = lock(&self.inner.registry)
            .sessions
            .get(&session)
            .map(|e| Arc::clone(&e.search))
            .ok_or(ClientError::NoSession)?;
        Ok(async move {
            let first = source.search(request.clone()).await;
            // A system time zone the server does not know is a 400 for
            // every search: ask once more without it (UTC day bounds).
            let reply = match first {
                Err(e)
                    if SearchFailure::from(&e) == SearchFailure::BadQuery
                        && request.tz.is_some() =>
                {
                    source
                        .search(SearchRequest {
                            tz: None,
                            ..request
                        })
                        .await
                }
                other => other,
            };
            reply.map_err(|e| SearchFailure::from(&e))
        })
    }

    /// Shows `window` around `message` (search hits, replies, pins): the
    /// answer is a `DeltaKind::JumpTarget` after the window's rows. Send it
    /// after (or with) the [`navigate`](Self::navigate) that shows the
    /// window; a window not open yet takes the jump when it opens.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn jump_to_message(
        &self,
        session: SessionId,
        window: WindowKey,
        message: owncord_proto::MessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::JumpToMessage { window, message })?)
    }

    /// Joins voice because the user clicked (`user_initiated: true`).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], [`ClientError::Busy`],
    /// [`ClientError::VoiceNotReady`] while the voice identity key loads, or
    /// [`ClientError::VoiceKey`] when its last load failed (another one is
    /// then started).
    pub fn join_voice(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<RequestId, ClientError> {
        self.join(session, channel, None)
    }

    /// [`ClientHandle::join_voice`] with the channel's password: the answer
    /// to a [`VoiceNotice::JoinRefused`] for a missing or wrong one.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::join_voice`].
    pub fn join_voice_with_password(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: SecretString,
    ) -> Result<RequestId, ClientError> {
        self.join(session, channel, Some(password))
    }

    fn join(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: Option<SecretString>,
    ) -> Result<RequestId, ClientError> {
        match self.inner.voice.join(session, channel, password) {
            Err(ClientError::VoiceNotReady) => Err(self
                .retry_identity(session)
                .map_or(ClientError::VoiceNotReady, ClientError::VoiceKey)),
            joined => joined,
        }
    }

    /// When the voice identity key failed to load, loads it again (one load
    /// at a time) and says what the last one ran into.
    fn retry_identity(&self, session: SessionId) -> Option<IdentityError> {
        let source = Arc::clone(
            lock(&self.inner.registry)
                .sessions
                .get(&session)?
                .identity
                .as_ref()?,
        );
        let failed = {
            let mut load = lock(&source.load);
            let failed = load.failed?;
            if std::mem::replace(&mut load.running, true) {
                return Some(failed);
            }
            failed
        };
        let (voice, stop) = (Arc::clone(&self.inner.voice), self.inner.root.clone());
        self.inner.runtime.spawn(async move {
            // Cancel safety: `cancelled` loses nothing, and a load dropped
            // at shutdown is made again at the next start.
            tokio::select! {
                () = stop.cancelled() => {}
                result = source.load() => source.set(&voice, session, result),
            }
        });
        Some(failed)
    }

    /// Sets the voice identity and pins `session`'s calls use; joins are
    /// refused with [`ClientError::VoiceNotReady`] until it is set.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], or [`ClientError::VoiceIdentity`] when
    /// the key does not parse, differs from the key the session sent in
    /// `auth`, or `security.me` is not the session's user.
    pub fn set_voice_security(
        &self,
        session: SessionId,
        security: CallSecurity,
    ) -> Result<(), ClientError> {
        self.inner.voice.set_security(session, security)
    }

    /// Leaves the call if it is held on `session`.
    pub fn leave_voice(&self, session: SessionId) {
        let _ = self.inner.voice.leave(session);
    }

    /// Mutes or unmutes the microphone of the held call and of every later
    /// call.
    pub fn set_voice_muted(&self, muted: bool) {
        self.inner.voice.set_muted(muted);
    }

    /// Deafens or undeafens the held call and every later call.
    pub fn set_voice_deafened(&self, deafened: bool) {
        self.inner.voice.set_deafened(deafened);
    }

    /// Volumes were imported into the store of [`Self::set_peer_volumes`]:
    /// the held call plays at them at once.
    pub fn peer_volumes_imported(&self) {
        self.inner.voice.volumes_imported();
    }

    /// Turns the camera on or off in the held call; nothing without one.
    /// Every other call starts with it off.
    pub fn set_voice_camera(&self, on: bool) {
        self.inner.voice.set_camera(on);
    }

    /// Tells the server whose shared screens the user watches in the held
    /// call; all of them each time. Every call starts with nobody.
    pub fn set_voice_watching(&self, users: Vec<UserId>) {
        self.inner.voice.set_watching(users);
    }

    /// Where the screen opens views on the cameras and shared screens of a
    /// call, and on this computer's camera.
    pub fn video(&self) -> owncord_voice_api::VideoViews {
        self.inner.engine.video()
    }

    /// Sets the playback volume of `user` on `session`'s server, for the
    /// held call and every later call on that server; a mute on this
    /// device ends with it.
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
        self.inner
            .voice
            .set_peer_sound(session, user, |_| volume.into())
    }

    /// Mutes `user` on this device only, or plays them again at the volume
    /// they had (the default one when that was 0).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn set_peer_muted(
        &self,
        session: SessionId,
        user: UserId,
        muted: bool,
    ) -> Result<(), ClientError> {
        self.inner.voice.set_peer_sound(session, user, |s| {
            let silent = !muted && s.volume.percent() == 0;
            let volume = if silent {
                PeerVolume::DEFAULT
            } else {
                s.volume
            };
            PeerSound { volume, muted }
        })
    }

    /// How this device plays `user` on `session`'s server.
    pub fn peer_sound(&self, session: SessionId, user: UserId) -> PeerSound {
        self.inner.voice.peer_sound(session, user)
    }

    /// The keys trusted for `user` on `session`'s server, newest first;
    /// `None` when they cannot be read.
    pub fn trusted_keys(&self, session: SessionId, user: UserId) -> Option<Vec<TrustedKey>> {
        voice_trust::trusted_keys(&*self.inner.voice.pins(session)?, user)
    }

    /// Trusts exactly `key` for `user`, whose safety number the user was
    /// shown and compared. A call held on `session` uses it at once; the
    /// future ends when the file is written.
    pub fn confirm_peer_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
    ) -> impl Future<Output = KeyChange> + Send + 'static {
        let change = match self.inner.voice.pins(session) {
            Some(pins) => voice_trust::confirm(&*pins, user, key),
            None => KeyChange::Failed,
        };
        if change == KeyChange::Done {
            self.inner.voice.pins_changed(session, user);
        }
        self.pins_saved(change)
    }

    /// Forgets an older key of `user`; the one they use in the call now and
    /// their only one stay ([`KeyChange::Kept`]). The future ends when the
    /// file is written.
    pub fn forget_peer_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
    ) -> impl Future<Output = KeyChange> + Send + 'static {
        let in_call = self.inner.voice.key_in_call(session, user);
        let change = match self.inner.voice.pins(session) {
            Some(pins) => voice_trust::forget(&*pins, user, key, in_call.as_deref()),
            None => KeyChange::Failed,
        };
        // What is known here of the call can be behind the engine: when it
        // was the key in use after all, the call takes it as a new one.
        if change == KeyChange::Done {
            self.inner.voice.pins_changed(session, user);
        }
        self.pins_saved(change)
    }

    /// `change` once it is on disk.
    fn pins_saved(&self, change: KeyChange) -> impl Future<Output = KeyChange> + Send + 'static {
        let store = lock(&self.inner.peer_pins).clone();
        async move {
            match store.filter(|_| change == KeyChange::Done) {
                Some(store) if store.flush().await.is_err() => KeyChange::NotSaved,
                _ => change,
            }
        }
    }

    /// What the user has to be told about voice; `None` when taken before.
    pub fn take_voice_notices(&self) -> Option<mpsc::Receiver<VoiceNotice>> {
        self.inner.voice.take_notices()
    }

    /// The UI pump applied the `SessionEnded` barrier of `session`.
    pub fn ack_session_ended(&self, session: SessionId) {
        lock(&self.inner.registry)
            .barriers
            .retain(|_, s| *s != session);
        self.inner.barrier_acked.notify_waiters();
    }

    /// Ordered teardown of one session (section 3.5).
    pub async fn teardown(&self, session: SessionId, kind: TeardownKind) -> TeardownReport {
        // Here and not in `shutdown`: a sign-out that answers while the app
        // quits must still find its sign-in.
        lock(&self.inner.registry).sign_ins.remove(&session);
        self.teardown_by(session, kind, None).await
    }

    /// Teardown with every bounded step also cut at `deadline`. Step 1 runs
    /// before the first `.await`; steps 2-5 run as a task of their own, so
    /// dropping this future does not stop them.
    async fn teardown_by(
        &self,
        session: SessionId,
        kind: TeardownKind,
        deadline: Option<Instant>,
    ) -> TeardownReport {
        let inner = &self.inner;
        // 1. Gate (synchronous): nothing more flows to voice or the UI, and
        // the profile's barrier is set before the session leaves the
        // registry, so no new session of the profile starts meanwhile. The
        // teardown is counted in the same section, so shutdown always finds
        // the session or its teardown.
        let (entry, running) = {
            let mut reg = lock(&inner.registry);
            let Some(entry) = reg.sessions.remove(&session) else {
                return TeardownReport::default();
            };
            inner.servers.remove(session);
            inner.broker.end_partition(&partition(session));
            inner.uploads.end_session(session);
            reg.barriers.insert(entry.profile.clone(), session);
            (entry, Running::new(inner))
        };
        #[cfg(test)]
        {
            let hook = lock(&inner.after_removal).clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        inner.deltas.close_gate(session);
        inner.alerts.close_gate(session);
        inner.voice.close_gate(session);
        entry.session.begin_teardown();
        let task = tokio::spawn(teardown_steps(
            Arc::clone(inner),
            session,
            kind,
            deadline,
            entry,
            running,
        ));
        task.await.unwrap_or(TeardownReport {
            aborted: true,
            ..TeardownReport::default()
        })
    }

    /// Process shutdown step 2 (section 3.6) within
    /// [`ClientTimings::shutdown`].
    pub async fn shutdown(&self) -> TeardownReport {
        self.shutdown_within(self.inner.timings.shutdown).await
    }

    /// Process shutdown step 2 (section 3.6) within one `budget`: every
    /// session torn down in parallel, then the voice engine closed and
    /// joined, then the root token. Teardowns end in time to leave
    /// [`ClientTimings::engine_close`] (at most half the budget) for the
    /// engine, which is closed even when a teardown hit the deadline.
    /// Teardowns already running (a sign-out) are waited for until the same
    /// deadline. The root token fires even if this future is dropped. The persist writer
    /// and the runtime are the caller's (bridge) steps.
    pub async fn shutdown_within(&self, budget: Duration) -> TeardownReport {
        let inner = &self.inner;
        let _root = inner.root.clone().drop_guard();
        let start = Instant::now();
        let deadline = start + budget;
        let teardowns_by = deadline - inner.timings.engine_close.min(budget / 2);
        inner.shutting_down.store(true, Ordering::SeqCst);
        let ids: Vec<SessionId> = lock(&inner.registry).sessions.keys().copied().collect();
        let mut set = tokio::task::JoinSet::new();
        for id in ids {
            let h = self.clone();
            set.spawn(async move {
                h.teardown_by(id, TeardownKind::SwitchServer, Some(teardowns_by))
                    .await
            });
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
        // Teardowns started before shutdown (a sign-out in progress) get
        // the same deadline.
        let others = async {
            loop {
                let done = inner.teardown_done.notified();
                if inner.teardowns.load(Ordering::SeqCst) == 0 {
                    return;
                }
                done.await;
            }
        };
        if tokio::time::timeout_at(teardowns_by.max(Instant::now()), others)
            .await
            .is_err()
        {
            report.aborted = true;
        }
        // Nothing is handed to the engine once its close has begun.
        inner.voice.close_engine();
        if tokio::time::timeout_at(deadline.max(Instant::now()), inner.engine.close())
            .await
            .is_err()
        {
            report.aborted = true;
        }
        inner.root.cancel();
        report
    }
}

/// Teardown steps 2-5 (section 3.5). Step 5 runs whatever the earlier steps
/// found.
async fn teardown_steps(
    inner: Arc<Inner>,
    session: SessionId,
    kind: TeardownKind,
    deadline: Option<Instant>,
    entry: Entry,
    _running: Running,
) -> TeardownReport {
    let step = |d: Duration| {
        let end = Instant::now() + d;
        deadline.map_or(end, |dl| end.min(dl))
    };
    let mut report = TeardownReport::default();

    // 2. Voice (bounded): leave over the still-open socket, or owe it.
    if let Some(rx) = inner.voice.teardown(session) {
        match tokio::time::timeout_at(step(inner.timings.voice), rx).await {
            Ok(Ok(LeaveOutcome::Sent)) => {}
            Ok(Ok(LeaveOutcome::Owed) | Err(_)) | Err(_) => report.leave_owed = true,
        }
    }

    // 3. Session (bounded): graceful close, then every task joined.
    let until = step(inner.timings.session);
    let exit = entry
        .session
        .finish(until.saturating_duration_since(Instant::now()))
        .await;
    report.leave_owed |= exit.leave_owed;
    report.aborted |= exit.aborted;
    if report.leave_owed && kind == TeardownKind::SwitchServer {
        lock(&inner.registry)
            .owed_leaves
            .insert(entry.profile.clone());
    }
    let mut router = entry.router;
    if tokio::time::timeout_at(step(inner.timings.session), &mut router)
        .await
        .is_err()
    {
        router.abort();
        let _ = router.await;
        report.aborted = true;
    }

    if let Some(unsent) = entry.unsent {
        // The session is over, so this is its last state. On sign-out the
        // folder goes right after.
        let until = step(inner.timings.session);
        if tokio::time::timeout_at(until, unsent.finish())
            .await
            .is_err()
        {
            report.aborted = true;
        }
    }

    // 4. Cache (sign-out and forget): the account's keychain entries and
    // directories first, then the logout call. The profile's barrier is
    // still set, so a new session of the profile waits for this step.
    if let Some(blobs) = &entry.blobs {
        // Closed on every teardown (closing keeps the files): before the
        // directory goes, so no late write creates it again, and on a
        // switch, so a later forget of this server finds no writer left.
        let blobs = Arc::clone(blobs);
        let _ = tokio::task::spawn_blocking(move || blobs.close()).await;
    }
    if kind != TeardownKind::SwitchServer {
        if let Some(account) = entry.account {
            remove_account(&inner.timings, kind, &account, entry.token, &mut report).await;
        } else if let Some(server) = entry.media {
            // Without a keychain nothing is kept here; the server is still
            // told to end the sign-in.
            let logout = server.logout(&entry.token);
            report.logout_failed = !matches!(
                tokio::time::timeout(inner.timings.logout, logout).await,
                Ok(Ok(()))
            );
        }
    }

    // 5. Domain: the barrier delta; the next session of this profile waits
    // for the UI to acknowledge it.
    inner.voice.unregister(session);
    let _ = owncord_core::DeltaSink::push(
        inner.deltas.as_ref(),
        DeltaGroup::new(session, Rev::default(), vec![DeltaKind::SessionEnded]),
    );
    report
}

/// How long the local removal of a sign-out may take before the server is
/// told beside it.
const LOGOUT_WAITS: Duration = Duration::from_secs(1);

/// Removes the account's keychain entries and directories, then asks the
/// server to end the sign-in with the session's token. A slow keychain does
/// not hold the server call back.
async fn remove_account(
    timings: &ClientTimings,
    kind: TeardownKind,
    account: &AccountData,
    token: SecretString,
    report: &mut TeardownReport,
) {
    let mut kinds = vec![
        AccountKind::Token,
        AccountKind::Password,
        AccountKind::OutboxKey,
    ];
    if kind == TeardownKind::Forget {
        kinds.push(AccountKind::Identity);
    }
    let local = async {
        let mut all = true;
        for k in kinds {
            all &= match KeychainAccount::new(k, account.user, &account.host) {
                Ok(name) => account.keychain.delete(&name).await.is_ok(),
                Err(_) => false,
            };
        }
        let dirs = account.dirs.clone();
        let warm = account.warm.clone();
        let removed = tokio::task::spawn_blocking(move || {
            if let Some(w) = &warm {
                w.close();
            }
            // Every folder is tried, even after one fails; emptied parents go too.
            owncord_persist::remove_account_dirs(&dirs)
        })
        .await
        .unwrap_or(false);
        all && removed
    };
    tokio::pin!(local);
    let logout = async { tokio::time::timeout(timings.logout, account.api.logout(token)).await };
    let (logout, removed) = match tokio::time::timeout(LOGOUT_WAITS, &mut local).await {
        Ok(removed) => (logout.await, removed),
        Err(_) => tokio::join!(logout, local),
    };
    report.cleanup_failed |= !removed;
    report.logout_failed = !matches!(logout, Ok(Ok(())));
}

/// Opens the account's blob cache off the async threads; a cache that does
/// not open keeps nothing on disk.
async fn open_blobs(dir: Option<PathBuf>) -> Option<Arc<BlobCache>> {
    let dir = dir?;
    let opened = tokio::task::spawn_blocking(move || {
        BlobCache::open(dir, owncord_persist::DEFAULT_BLOB_CACHE_BYTES)
    })
    .await;
    match opened {
        Ok(Ok(cache)) => Some(Arc::new(cache)),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "the picture cache did not open: pictures are not kept on disk");
            None
        }
        Err(_) => None,
    }
}

/// The broker partition of `session`: its own, so an ended session's
/// fetches, cache entries and connections never serve the next one.
fn partition(session: SessionId) -> String {
    format!("session-{}", session.get())
}

/// [`ClientHandle::media_fetch`]: looks the session up when a fetch starts,
/// so no fetch starts after its session ended (one already running ends on
/// its own or through `ImageStore::end_session`).
struct SessionMedia {
    inner: std::sync::Weak<Inner>,
}

impl crate::images::MediaFetch for SessionMedia {
    fn fetch(
        &self,
        session: SessionId,
        path: String,
        cap: u64,
    ) -> crate::images::store::BoxFuture<'_, Result<MediaReply, TransportError>> {
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let (transport, token) = found.ok_or(TransportError::Closed)?;
            transport
                .get_media(&path, Some(&token), Some(MediaKind::Image), cap)
                .await
        })
    }

    fn blobs(&self, session: SessionId) -> Option<Arc<BlobCache>> {
        let inner = self.inner.upgrade()?;
        let reg = lock(&inner.registry);
        reg.sessions.get(&session)?.blobs.clone()
    }

    fn external(
        &self,
        session: SessionId,
        url: Arc<str>,
    ) -> crate::images::store::BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        let broker = self.inner.upgrade().map(|inner| Arc::clone(&inner.broker));
        Box::pin(async move {
            let broker = broker.ok_or(Failure::Unavailable)?;
            broker.image(&partition(session), ImageRef::Url(&url)).await
        })
    }

    fn preview(
        &self,
        session: SessionId,
        url: Arc<str>,
    ) -> crate::images::store::BoxFuture<'_, Result<crate::images::SitePreview, Failure>> {
        let broker = self.inner.upgrade().map(|inner| Arc::clone(&inner.broker));
        Box::pin(async move {
            let broker = broker.ok_or(Failure::Unavailable)?;
            let p = broker.preview(&partition(session), &url).await?;
            let image_size = p
                .image_width
                .zip(p.image_height)
                .filter(|&(w, h)| w > 0 && h > 0);
            Ok(crate::images::SitePreview {
                title: p.title,
                description: p.description,
                site_name: p.site_name,
                has_image: p.image.is_some(),
                image_size,
            })
        })
    }

    fn forget_external(&self) {
        if let Some(inner) = self.inner.upgrade() {
            // Under the registry's lock, so a session that ends meanwhile
            // stays ended.
            let reg = lock(&inner.registry);
            for &id in reg.sessions.keys() {
                inner.broker.end_partition(&partition(id));
                inner.broker.open_partition(&partition(id));
            }
        }
    }

    /// The page's preview again (from the broker's cache, as a rule), for a
    /// handle that is current in the partition, then its picture (D-211).
    fn preview_image(
        &self,
        session: SessionId,
        url: Arc<str>,
    ) -> crate::images::store::BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        let broker = self.inner.upgrade().map(|inner| Arc::clone(&inner.broker));
        Box::pin(async move {
            let broker = broker.ok_or(Failure::Unavailable)?;
            let part = partition(session);
            let handle = broker
                .preview(&part, &url)
                .await?
                .image
                .ok_or(Failure::WrongType)?;
            broker.image(&part, ImageRef::Handle(&handle)).await
        })
    }
}

impl crate::downloads::FileSaver for SessionMedia {
    fn save(
        &self,
        session: SessionId,
        id: String,
        dest: PathBuf,
        progress: Arc<std::sync::atomic::AtomicU64>,
    ) -> crate::images::store::BoxFuture<'static, Result<u64, crate::downloads::SaveError>> {
        use crate::downloads::{MAX_DOWNLOAD_BYTES, SaveError, file_path, write_pieces};
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let path = file_path(&id)?;
            let (transport, token) = found.ok_or(SaveError::NoSession)?;
            let mut body = transport
                .download_media(&path, Some(&token), MAX_DOWNLOAD_BYTES)
                .await?;
            write_pieces(&mut body, &dest, &progress).await
        })
    }

    fn open_dir(&self, session: SessionId) -> Option<PathBuf> {
        let inner = self.inner.upgrade()?;
        let reg = lock(&inner.registry);
        let blobs = reg
            .sessions
            .get(&session)?
            .account
            .as_ref()?
            .blobs
            .clone()?;
        // The blob cache sits in the account's cache folder (D-153).
        Some(blobs.parent()?.join("opened"))
    }
}

impl crate::clips::ClipFetch for SessionMedia {
    fn fetch_clip(
        &self,
        session: SessionId,
        id: String,
        cap: u64,
    ) -> crate::images::store::BoxFuture<'static, Result<MediaReply, TransportError>> {
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let path = crate::downloads::file_path(&id).map_err(|_| TransportError::Closed)?;
            let (transport, token) = found.ok_or(TransportError::Closed)?;
            transport
                .get_media(&path, Some(&token), Some(MediaKind::Audio), cap)
                .await
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use owncord_core::SessionConfig;
    use owncord_testserver::{FakeServer, ManualClock, MemConnector};
    use owncord_voice_api::{FakeVoiceEngine, output_channel};

    use super::*;

    async fn connect_fake(h: &ClientHandle, server: &FakeServer, device: &str) -> SessionId {
        server.add_account(device, 7, "me");
        h.connect(ConnectParams {
            profile: format!("fake/{device}"),
            token: SecretString::from(device),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            warm: None,
            search: server.search(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            uploads: server.uploads(),
            config: SessionConfig::default(),
            clock: Arc::new(ManualClock::new(1_800_000_000_000)),
            identity_public_key: None,
            first_sign_in: false,
            leave_owed: false,
            account: None,
            server: None,
            media: None,
        })
        .await
        .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_teardown_drops_the_sign_in_and_shutdown_does_not() {
        let server = FakeServer::new();
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let live = || Live {
            key: "chat.example:443".to_owned(),
            user: None,
        };
        let closed = connect_fake(&h, &server, "device-a").await;
        let open = connect_fake(&h, &server, "device-b").await;
        h.note_sign_in(closed, live());
        h.note_sign_in(open, live());

        h.teardown(closed, TeardownKind::SwitchServer).await;
        assert_eq!(h.sign_in_of(closed), None);
        h.shutdown().await;
        assert_eq!(h.sign_in_of(open), Some(live()));
    }

    /// Shutdown that starts while a UI teardown has removed its session
    /// from the registry, but not yet run the rest of step 1, still waits
    /// for that teardown before it closes the voice engine.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn shutdown_waits_for_a_teardown_just_past_its_registry_section() {
        let server = FakeServer::new();
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let sid = connect_fake(&h, &server, "device-a").await;

        // The teardown stops right after its registry section until released.
        let (reached_tx, reached_rx) = sync_channel::<()>(1);
        let (release_tx, release_rx) = sync_channel::<()>(1);
        let release_rx = Mutex::new(release_rx);
        *lock(&h.inner.after_removal) = Some(Arc::new(move || {
            let _ = reached_tx.send(());
            let _ = lock(&release_rx).recv();
        }));
        let ui = h.clone();
        let teardown =
            tokio::spawn(async move { ui.teardown(sid, TeardownKind::SwitchServer).await });
        tokio::task::spawn_blocking(move || reached_rx.recv().unwrap())
            .await
            .unwrap();
        assert!(lock(&h.inner.registry).sessions.is_empty());

        let quit = h.clone();
        let shutdown = tokio::spawn(async move { quit.shutdown().await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            engine.close_count(),
            0,
            "the engine closed under a teardown"
        );
        assert!(!shutdown.is_finished());

        release_tx.send(()).unwrap();
        let report = shutdown.await.unwrap();
        assert!(!report.aborted, "{report:?}");
        assert!(!teardown.await.unwrap().aborted);
        assert_eq!(engine.close_count(), 1);
        assert_eq!(h.inner.teardowns.load(Ordering::SeqCst), 0);
    }

    /// Media fetches go only through a live session with a transport: an
    /// unknown session and one over an in-process connector fetch nothing.
    #[tokio::test]
    async fn media_fetch_needs_a_live_session_with_a_transport() {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let fetch = client.handle().media_fetch();
        let unknown = SessionId::new(99).unwrap();
        let err = fetch
            .fetch(unknown, "/api/v1/files/a/thumb".into(), 1024)
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Closed));
        drop(client);
        let err = fetch
            .fetch(unknown, "/api/v1/files/a/thumb".into(), 1024)
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Closed), "client gone");
    }

    /// Each session has its own broker partition for content from other
    /// sites while it is registered: its fetches are checked (an address
    /// the broker blocks is refused as such), and once it is torn down a
    /// late fetch is refused before any check, so it never reaches the next
    /// session's partition.
    #[tokio::test]
    async fn external_images_use_the_session_partition_until_teardown() {
        let server = FakeServer::new();
        server.add_account("device-a", 7, "me");
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let fetch = h.media_fetch();
        let url: Arc<str> = Arc::from("https://127.0.0.1/cat.png");
        let unknown = SessionId::new(99).unwrap();
        assert_eq!(
            fetch.external(unknown, Arc::clone(&url)).await,
            Err(Failure::Unavailable),
            "no partition for a session that never started"
        );
        let sid = h
            .connect(ConnectParams {
                profile: "fake/device-a".into(),
                token: SecretString::from("device-a"),
                connector: Arc::new(MemConnector::new(server.clone())),
                history: server.history(),
                dms: server.dms(),
                assets: server.assets(),
                warm: None,
                search: server.search(),
                profile_source: server.profile(),
                privacy_source: server.privacy(),
                uploads: server.uploads(),
                config: SessionConfig::default(),
                clock: Arc::new(ManualClock::new(1_800_000_000_000)),
                identity_public_key: None,
                first_sign_in: false,
                leave_owed: false,
                account: None,
                server: None,
                media: None,
            })
            .await
            .unwrap();
        assert_eq!(
            fetch.external(sid, Arc::clone(&url)).await,
            Err(Failure::BlockedDestination)
        );
        assert_eq!(
            fetch.preview(sid, Arc::clone(&url)).await,
            Err(Failure::BlockedDestination),
            "previews go through the same partition"
        );
        fetch.forget_external();
        assert_eq!(
            fetch.external(sid, Arc::clone(&url)).await,
            Err(Failure::BlockedDestination),
            "open again after everything was forgotten"
        );
        h.teardown(sid, TeardownKind::SwitchServer).await;
        assert_eq!(
            fetch.external(sid, Arc::clone(&url)).await,
            Err(Failure::Unavailable),
            "an ended session's partition is gone"
        );
        fetch.forget_external();
        assert_eq!(
            fetch.external(sid, Arc::clone(&url)).await,
            Err(Failure::Unavailable),
            "forgetting never brings an ended session back"
        );
        assert_eq!(
            fetch.preview(sid, Arc::clone(&url)).await,
            Err(Failure::Unavailable)
        );
        assert_eq!(
            fetch.preview_image(sid, url).await,
            Err(Failure::Unavailable)
        );
    }
}
