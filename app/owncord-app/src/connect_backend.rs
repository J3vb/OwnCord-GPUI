//! `ConnectBackend` over the client's sign-in flow: each step runs on tokio
//! and resolves on the UI thread. The pending secrets (what a step sends
//! again after a certificate prompt or a busy server, the TOTP challenge, the signed-in
//! token while a sign-out finishes, and, with Remember password ticked, the
//! password until the session starts) stay here, never in view state.
//! The remembered password is read from the keychain here too, so it never
//! reaches the form.

mod account;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, ImportDone, ImportRowState, ImportServer, RecoverForm,
    RegisterForm, Registrations, SavedFileNotice, SignInNote, SignInRequest, SignedInfo,
    StepFailure, StepTask,
};
use gpui::{App, Entity, SharedString, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::import::{Found, ImportIssue, ImportPart, ImportSource, ImportTarget};
use owncord_client::persistence::{LoadIssue, SavedDoc};
use owncord_client::server_icons::ServerIcons;
use owncord_client::types::{
    FailureKind, PendingCert, PinStore, SecretString, ServerInfo, SessionId, UserId,
};
use owncord_client::{
    AppPaths, ClientError, ClientHandle, Connected, FlowError, Persistence, ProfileError,
    ProfileStore, RegisterStep, Registration, Retry, SavedPassword, SavedServer, ServerHealth,
    SignInFlow, SignInStep, SignedIn, Target, TeardownKind, TotpChallenge,
};
use owncord_ui::ServerPictures;
use owncord_viewmodel::ServerList;
use tokio::sync::{OnceCell, RwLock};

/// How long a session with a full command queue is left alone before it is
/// asked again to go on.
const RESUME_RETRY: Duration = Duration::from_millis(100);

/// A boxed `Send` future.
pub type StepFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The flow steps [`ClientConnect`] drives: [`SignInFlow`] in the app, a
/// fake in tests.
pub trait SignInSteps: Send + Sync + 'static {
    /// See [`SignInFlow::target`].
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::target`].
    fn target(&self, address: &str) -> Result<Target, FlowError>;
    /// See [`SignInFlow::password`].
    fn password<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        password: SecretString,
    ) -> StepFuture<'a, Result<SignInStep, FlowError>>;
    /// See [`SignInFlow::register`].
    fn register<'a>(
        &'a self,
        target: &'a Target,
        registration: Registration,
    ) -> StepFuture<'a, Result<RegisterStep, FlowError>>;
    /// See [`SignInFlow::recover`].
    fn recover<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepFuture<'a, Result<SignedIn, FlowError>>;
    /// See [`SignInFlow::server_info`].
    fn server_info<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<ServerInfo, FlowError>>;
    /// See [`SignInFlow::kept_session`].
    fn kept_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        remembered: bool,
    ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>>;
    /// See [`SignInFlow::totp`].
    fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>>;
    /// See [`SignInFlow::trust`].
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::trust`].
    fn trust(&self, pending: &PendingCert) -> Result<(), FlowError>;
    /// See [`SignInFlow::connect`].
    fn connect<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        signed: SignedIn,
        remembered: bool,
    ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>>;
    /// See [`SignInFlow::forget_token`].
    fn forget_token<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::keep_for_run`].
    fn keep_for_run<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, ()>;
    /// See [`SignInFlow::end_run_sessions`].
    fn end_run_sessions(&self) -> StepFuture<'_, ()>;
    /// See [`SignInFlow::end_session`].
    fn end_session<'a>(&'a self, target: &'a Target, signed: SignedIn) -> StepFuture<'a, ()>;
    /// See [`SignInFlow::remove_sign_in`].
    fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::forget_accounts`].
    fn forget_accounts<'a>(&'a self, key: &'a str, users: &'a [UserId]) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::health`].
    fn health<'a>(&'a self, address: &'a str)
    -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)>;
    /// See [`SignInFlow::server_icon`].
    fn server_icon<'a>(&'a self, target: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>>;
    /// See [`SignInFlow::saved_password`].
    fn saved_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, SavedPassword>;
    /// See [`SignInFlow::save_password`].
    fn save_password<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        password: SecretString,
    ) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::drop_password`].
    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool>;
}

impl SignInSteps for SignInFlow {
    fn target(&self, address: &str) -> Result<Target, FlowError> {
        SignInFlow::target(self, address)
    }

    fn password<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        password: SecretString,
    ) -> StepFuture<'a, Result<SignInStep, FlowError>> {
        Box::pin(SignInFlow::password(self, target, username, password))
    }

    fn register<'a>(
        &'a self,
        target: &'a Target,
        registration: Registration,
    ) -> StepFuture<'a, Result<RegisterStep, FlowError>> {
        Box::pin(SignInFlow::register(self, target, registration))
    }

    fn recover<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepFuture<'a, Result<SignedIn, FlowError>> {
        Box::pin(SignInFlow::recover(
            self,
            target,
            username,
            secret,
            new_password,
        ))
    }

    fn server_info<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<ServerInfo, FlowError>> {
        Box::pin(SignInFlow::server_info(self, target))
    }

    fn kept_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        remembered: bool,
    ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>> {
        Box::pin(SignInFlow::kept_session(self, target, user, remembered))
    }

    fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>> {
        Box::pin(SignInFlow::totp(self, challenge, code))
    }

    fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
        SignInFlow::trust(self, pending)
    }

    fn connect<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        signed: SignedIn,
        remembered: bool,
    ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>> {
        Box::pin(SignInFlow::connect(
            self, client, target, signed, remembered,
        ))
    }

    fn forget_token<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::forget_token(self, key, user))
    }

    fn keep_for_run<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, ()> {
        Box::pin(SignInFlow::keep_for_run(self, key, user))
    }

    fn end_run_sessions(&self) -> StepFuture<'_, ()> {
        Box::pin(SignInFlow::end_run_sessions(self))
    }

    fn end_session<'a>(&'a self, target: &'a Target, signed: SignedIn) -> StepFuture<'a, ()> {
        Box::pin(SignInFlow::end_session(self, target, signed))
    }

    fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::remove_sign_in(self, key, user))
    }

    fn forget_accounts<'a>(&'a self, key: &'a str, users: &'a [UserId]) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::forget_accounts(self, key, users))
    }

    fn health<'a>(
        &'a self,
        address: &'a str,
    ) -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)> {
        Box::pin(SignInFlow::health(self, address))
    }

    fn server_icon<'a>(&'a self, target: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>> {
        Box::pin(SignInFlow::server_icon(self, target))
    }

    fn saved_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, SavedPassword> {
        Box::pin(SignInFlow::saved_password(self, key, user))
    }

    fn save_password<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        password: SecretString,
    ) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::save_password(self, key, user, password))
    }

    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::drop_password(self, key, user))
    }
}

/// A step stopped by a certificate prompt or a busy server, with all it
/// takes to send it again.
#[derive(Clone)]
enum Resume {
    /// The kept session of this account, or its saved password when
    /// `saved`.
    Kept {
        username: String,
        user: UserId,
        saved: bool,
    },
    Password {
        username: String,
        password: SecretString,
    },
    LookUp,
    Register(Registration),
    Recover {
        username: String,
        secret: SecretString,
        new_password: SecretString,
    },
}

type StepResult = Result<BackendStep, StepFailure>;

/// Runs `step` on the runtime and tells the user what it found about the
/// server `name`.
fn show_notes(
    name: String,
    step: impl Future<Output = Vec<SignInNote>> + Send + 'static,
    cx: &mut App,
) {
    let task = spawn_tokio(cx, step);
    cx.spawn(async move |cx| {
        let Ok(notes) = task.await else {
            return;
        };
        cx.update(|cx| {
            for note in notes {
                note.toast(&name).show(cx);
            }
        });
    })
    .detach();
}

fn failure(e: &FlowError) -> StepFailure {
    StepFailure {
        kind: e.kind(),
        said: e.said().cloned(),
    }
}

fn busy(e: &FlowError) -> BackendStep {
    BackendStep::Busy(e.said().and_then(|s| s.retry_after))
}

#[derive(Default)]
struct Pending {
    target: Option<Target>,
    resume: Option<Resume>,
    totp: Option<TotpChallenge>,
    signed: Option<SignedIn>,
    cert: Option<PendingCert>,
    /// The address and username of the attempt, saved once it connects.
    who: Option<(String, String)>,
    /// What to remember once it connects.
    keep: Keep,
    /// The account whose saved password this attempt sent, so a refusal
    /// forgets it.
    saved_from: Option<UserId>,
}

/// The Remember password and Auto connect choice of an attempt.
#[derive(Default)]
enum Keep {
    /// Remember nothing; a password remembered before is forgotten.
    #[default]
    Nothing,
    /// Whatever was chosen before stays.
    AsItWas,
    /// The password remembered before stays; sign in at launch when `auto`.
    Saved { auto: bool },
    /// Remember this password, and sign in at launch when `auto`.
    Password { password: SecretString, auto: bool },
}

/// The sign-in screen's notice for a saved file that did not load.
fn notice(p: &owncord_client::persistence::LoadProblem) -> SavedFileNotice {
    let path = SharedString::from(p.path.display().to_string());
    match (p.doc, p.issue) {
        (SavedDoc::Folders, _) => SavedFileNotice::FolderUnusable(path),
        (_, LoadIssue::Newer) => SavedFileNotice::Newer(path),
        (SavedDoc::Pins, LoadIssue::Unreadable) => SavedFileNotice::PinsUnreadable(path),
        (SavedDoc::Servers, LoadIssue::Unreadable) => SavedFileNotice::ServersUnreadable(path),
        // Voice stays off this run (D-53); sign-in still works.
        (SavedDoc::IdentityPins, LoadIssue::Unreadable) => {
            SavedFileNotice::VoicePinsUnreadable(path)
        }
        (SavedDoc::Settings, LoadIssue::Unreadable) => SavedFileNotice::SettingsUnreadable(path),
    }
}

/// A session this backend started.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Live {
    key: String,
    session: SessionId,
    user: Option<UserId>,
}

/// One attempt: what it keeps, and how many of its steps run.
#[derive(Default)]
struct Attempt {
    pending: Mutex<Pending>,
    running: AtomicUsize,
}

impl Attempt {
    fn idle(&self) -> bool {
        self.running.load(Ordering::SeqCst) == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Held by a running step.
struct Running(Arc<Attempt>);

impl Running {
    fn start(attempt: Arc<Attempt>) -> Self {
        attempt.running.fetch_add(1, Ordering::SeqCst);
        Self(attempt)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The production backend.
#[derive(Clone)]
pub struct ClientConnect {
    flow: Arc<OnceCell<Arc<dyn SignInSteps>>>,
    pins: Arc<PinStore>,
    pub(crate) profiles: Arc<ProfileStore>,
    /// The icons kept on disk.
    pub(crate) icons: Arc<ServerIcons>,
    /// The tabs, whose names follow what the servers say (none in tests).
    pub(crate) servers: Option<WeakEntity<ServerList>>,
    notices: Arc<[SavedFileNotice]>,
    client: ClientHandle,
    /// The attempt this value works on.
    attempt: Arc<Attempt>,
    /// The newest attempt. A step still running for an older one keeps its
    /// own state, so the two never mix.
    latest: Arc<Mutex<Arc<Attempt>>>,
    /// Held to remove what a log out left behind, shared by sign-ins: a
    /// removal never takes what a new one just saved.
    removals: Arc<RwLock<()>>,
    /// Sessions this backend started, by server key, so removing the
    /// server ends them.
    live: Arc<Mutex<Vec<Live>>>,
    /// The launch sign-in was handed out (once per run).
    auto_taken: Arc<AtomicBool>,
    /// The last account signed in here was deleted: the sign-in screen says
    /// so until the next attempt.
    deleted: Arc<AtomicBool>,
    /// Where account folders live (warm start, pictures); `None` keeps
    /// none.
    paths: Option<AppPaths>,
    /// Where an import goes; `None` turns the import off (tests).
    import: Option<ImportTarget>,
    /// What the last offer read from the current client.
    found: Arc<Mutex<Option<Found>>>,
}

impl ClientConnect {
    /// A backend over `client` and the saved stores of `persistence`; the
    /// keychain opens on first use.
    pub fn new(client: ClientHandle, persistence: &Persistence) -> Self {
        let notices = persistence.problems().iter().map(notice).collect();
        let import = ImportTarget::new(persistence).with_settings(client.settings());
        Self {
            flow: Arc::new(OnceCell::new()),
            pins: Arc::clone(&persistence.pins),
            profiles: Arc::clone(&persistence.profiles),
            icons: Arc::new(ServerIcons::open(persistence.disk().map(|(p, _)| p))),
            servers: None,
            notices,
            client,
            attempt: Arc::default(),
            latest: Arc::default(),
            removals: Arc::default(),
            live: Arc::default(),
            auto_taken: Arc::default(),
            deleted: Arc::default(),
            paths: persistence.disk().map(|(p, _)| p.clone()),
            import: Some(import),
            found: Arc::default(),
        }
    }

    /// A backend over `client` driving `steps`, saving servers to
    /// `profiles`.
    pub fn with_steps(
        client: ClientHandle,
        steps: Arc<dyn SignInSteps>,
        profiles: Arc<ProfileStore>,
    ) -> Self {
        Self {
            flow: Arc::new(OnceCell::new_with(Some(steps))),
            pins: Arc::new(PinStore::new(None)),
            profiles,
            icons: Arc::default(),
            servers: None,
            notices: Arc::from([]),
            client,
            attempt: Arc::default(),
            latest: Arc::default(),
            removals: Arc::default(),
            live: Arc::default(),
            auto_taken: Arc::default(),
            deleted: Arc::default(),
            paths: None,
            import: None,
            found: Arc::default(),
        }
    }

    /// Names the tabs of `servers` as their servers say.
    #[must_use]
    pub fn naming(mut self, servers: &Entity<ServerList>) -> Self {
        self.servers = Some(servers.downgrade());
        self
    }

    /// Removes the pictures kept on this PC, of every account
    /// (Settings > Advanced). `false` when a file could not be removed.
    pub fn clear_image_cache(&self, cx: &mut App) -> gpui::Task<bool> {
        let (client, paths) = (self.client.clone(), self.paths.clone());
        cx.background_executor()
            .spawn(async move { client.clear_image_cache(paths.as_ref()) })
    }

    /// Logs out of `session` (UI-17): this account's remembered password
    /// and Auto connect for its server are cleared first, so no later
    /// launch signs in with them, then the session is torn down as a
    /// sign-out (its token and saved password leave the keychain and the
    /// server is told). A session that is not live any more (a second
    /// press) changes nothing.
    pub fn log_out(&self, session: SessionId, cx: &mut App) {
        let Some(account) = self.forget_login(session) else {
            return;
        };
        let name = self.server_name(&account.key);
        let this = self.clone();
        show_notes(
            name,
            async move { this.end_sign_in(session, &account).await },
            cx,
        );
    }

    /// Ends the sign-ins that are not to outlive this run (at quit).
    pub async fn end_run_sessions(&self) {
        if let Some(flow) = self.flow.get() {
            flow.end_run_sessions().await;
        }
    }

    /// Removes what earlier log outs could not, once per start.
    pub fn retry_removals(&self, cx: &mut App) {
        let left: Vec<(String, UserId)> = (self.profiles.list().into_iter())
            .flat_map(|s| {
                let key = s.key;
                (s.unremoved.into_iter()).map(move |user| (key.clone(), user))
            })
            .collect();
        if left.is_empty() {
            return;
        }
        let this = self.clone();
        spawn_tokio(cx, async move {
            let flow = this.flow().await;
            for (key, user) in left {
                let _alone = this.removals.write().await;
                // A sign-in since the log out owns the entries again.
                let still = (this.profiles.list().iter())
                    .any(|s| s.key == key && s.unremoved.contains(&user));
                if still && flow.remove_sign_in(&key, user).await {
                    let _ = this.profiles.set_unremoved(&key, user, false);
                }
            }
        })
        .detach();
    }

    fn server_name(&self, key: &str) -> String {
        (self.profiles.list().iter())
            .find(|s| s.key == key)
            .map_or_else(|| key.to_owned(), |s| s.shown_name().to_owned())
    }

    /// Takes `session` off the live list and clears its account's saved
    /// sign-in; `None` when it is not live any more.
    fn forget_login(&self, session: SessionId) -> Option<Live> {
        let account = self.take_live(session)?;
        if self.remembers(&account)
            && let Err(e) = self.profiles.set_login(&account.key, None, false)
        {
            tracing::warn!(error = %e, "the saved sign-in was not cleared");
        }
        Some(account)
    }

    /// Whether this PC remembers the password of `account`.
    fn remembers(&self, account: &Live) -> bool {
        account.user.is_some()
            && (self.profiles.list().iter())
                .any(|s| s.key == account.key && s.remembered == account.user)
    }

    /// Ends the sign-in of `session` and returns what the user should know.
    async fn end_sign_in(&self, session: SessionId, account: &Live) -> Vec<SignInNote> {
        // Marked before anything runs, so a quit in between is caught up on.
        if let Some(user) = account.user {
            let _ = self.profiles.set_unremoved(&account.key, user, true);
        }
        let token = async {
            match account.user {
                Some(user) => {
                    let flow = self.flow().await;
                    flow.forget_token(&account.key, user).await
                }
                None => true,
            }
        };
        let teardown = self.client.teardown(session, TeardownKind::SignOut);
        let (report, _) = tokio::join!(teardown, token);
        let mut notes = Vec::new();
        if report.cleanup_failed {
            notes.push(SignInNote::LogOutNotRemoved);
        } else if let Some(user) = account.user {
            let _ = self.profiles.set_unremoved(&account.key, user, false);
        }
        if report.logout_failed {
            notes.push(SignInNote::LogOutNotTold);
        }
        if !notes.is_empty() {
            tracing::warn!(?report, "log out finished with leftovers");
        }
        notes
    }

    /// Takes `session` off the sessions this backend started; `None` when it
    /// was closed before.
    fn take_live(&self, session: SessionId) -> Option<Live> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let at = live.iter().position(|l| l.session == session)?;
        Some(live.remove(at))
    }

    /// Closes `session` and leaves everything saved as it is, its sign-in
    /// included: the server stays in the list and can be opened again.
    pub fn close_server(&self, session: SessionId, cx: &mut App) {
        if self.take_live(session).is_none() {
            return;
        }
        let client = self.client.clone();
        spawn_tokio(cx, async move {
            client.teardown(session, TeardownKind::SwitchServer).await;
        })
        .detach();
    }

    /// Removes the server of `session` from the saved list with all it kept
    /// here, and ends the session.
    pub fn remove_server(&self, session: SessionId, cx: &mut App) {
        let key = {
            let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            live.iter()
                .find(|l| l.session == session)
                .map(|l| l.key.clone())
        };
        let Some(key) = key else {
            return;
        };
        self.forget_server(&key, cx);
        // A server that is not in the list any more only closes.
        self.close_server(session, cx);
    }

    /// Pins the certificate the user accepted while `session` waited for the
    /// answer, and lets it dial again. A pin that was not stored makes the
    /// session ask again.
    pub fn trust_for_session(&self, session: SessionId, pending: PendingCert, cx: &mut App) {
        let this = self.clone();
        spawn_tokio(cx, async move {
            if let Err(e) = this.flow().await.trust(&pending) {
                tracing::warn!(error = %e, "the certificate was not pinned");
            }
            // The question is gone, so a full queue is tried until it takes
            // this: nothing else would dial again.
            loop {
                match this.client.resume_after_certificate(session) {
                    Err(ClientError::Busy) => tokio::time::sleep(RESUME_RETRY).await,
                    Err(e) => break tracing::warn!(error = %e, "the session was not resumed"),
                    Ok(()) => break,
                }
            }
        })
        .detach();
    }

    fn blocked(&self) -> bool {
        self.notices.iter().any(SavedFileNotice::blocks_sign_in)
    }

    /// A backend for a new attempt, with nothing pending.
    fn fresh(&self) -> Self {
        let mut fresh = self.clone();
        fresh.attempt = Arc::default();
        let latest = self.latest.lock();
        *latest.unwrap_or_else(PoisonError::into_inner) = Arc::clone(&fresh.attempt);
        fresh
    }

    /// A backend going on with the newest attempt.
    fn current(&self) -> Self {
        let mut current = self.clone();
        current.attempt = self.newest();
        current
    }

    fn newest(&self) -> Arc<Attempt> {
        let latest = self.latest.lock();
        Arc::clone(&latest.unwrap_or_else(PoisonError::into_inner))
    }

    fn with<R>(&self, f: impl FnOnce(&mut Pending) -> R) -> R {
        f(&mut self.attempt.lock())
    }

    pub(crate) async fn flow(&self) -> Arc<dyn SignInSteps> {
        Arc::clone(
            self.flow
                .get_or_init(|| async {
                    let pins = Arc::clone(&self.pins);
                    let mut flow = SignInFlow::open_with_pins(pins).await;
                    if let Some(paths) = &self.paths {
                        flow = flow.with_paths(paths.clone());
                    }
                    Arc::new(flow) as Arc<dyn SignInSteps>
                })
                .await,
        )
    }

    /// Runs a step of the newest attempt.
    fn spawn(&self, cx: &App, step: impl Future<Output = StepResult> + Send + 'static) -> StepTask {
        let running = Running::start(self.newest());
        let task = spawn_tokio(cx, async move {
            let _running = running;
            step.await
        });
        cx.background_executor()
            .spawn(async move { task.await.unwrap_or(Err(FailureKind::Session.into())) })
    }

    /// Saves the server that just connected (section 4.9). A list that
    /// cannot take it is logged, not shown: the session runs either way.
    fn remember(
        &self,
        target: &Target,
        address: &str,
        username: &str,
        user: Option<UserId>,
    ) -> Result<Vec<UserId>, ()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        self.profiles
            .remember(target.key().as_str(), address, username, user, now)
            .map_err(|e| tracing::warn!(error = %e, "the server was not added to the saved list"))
    }

    /// Whether the sign-in of `user` is to outlive this run: Remember
    /// password was ticked, now or when the account was saved.
    fn keeps(&self, target: &Target, user: Option<UserId>) -> bool {
        self.with(|s| match s.keep {
            Keep::Password { .. } | Keep::Saved { .. } => true,
            Keep::Nothing => false,
            Keep::AsItWas => (self.profiles.list().iter())
                .any(|p| p.key == target.key().as_str() && p.remembered == user),
        })
    }

    /// Remembers (or forgets) the password of the account that just
    /// connected, after `connect` returned `Ok` (section 3.5), and records
    /// the choice on the saved server. A password remembered before for
    /// another account of the server is forgotten.
    /// When the server did not name the account, nothing is remembered.
    /// A save that failed (or timed out and may still land) is followed by
    /// a delete, which the keychain's per-account lock orders after it.
    /// Returns `false` when the password was to be remembered and is not.
    async fn keep_login(
        &self,
        flow: &dyn SignInSteps,
        key: &str,
        user: Option<UserId>,
        keep: Keep,
    ) -> bool {
        if matches!(keep, Keep::AsItWas) {
            return true;
        }
        let wanted = !matches!(keep, Keep::Nothing);
        let (saved, auto) = match (user, keep) {
            (Some(u), Keep::Password { password, auto }) => {
                (flow.save_password(key, u, password).await, auto)
            }
            // A sign-out may have removed it while this sign-in ran.
            (Some(u), Keep::Saved { auto }) => {
                let found = flow.saved_password(key, u).await;
                (!matches!(found, SavedPassword::Missing), auto)
            }
            _ => (false, false),
        };
        if let (false, Some(u)) = (saved, user) {
            flow.drop_password(key, u).await;
        }
        let remembered = user.filter(|_| saved);
        match self.profiles.set_login(key, remembered, auto) {
            Ok(Some(before)) if Some(before) != user => {
                flow.drop_password(key, before).await;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "the sign-in choice was not saved");
                if let Some(u) = remembered {
                    flow.drop_password(key, u).await;
                }
                if wanted && let Some(u) = user {
                    flow.keep_for_run(key, u).await;
                }
                return !wanted;
            }
        }
        if wanted
            && !saved
            && let Some(u) = user
        {
            // Not remembered after all: the token lasts this run only.
            flow.keep_for_run(key, u).await;
        }
        saved || !wanted
    }

    /// The account remembered for `username` at the saved server `key`.
    fn remembered(&self, key: &str, username: &str) -> Option<UserId> {
        let server = self.profiles.list().into_iter().find(|s| s.key == key)?;
        server.remembered.filter(|_| server.username == username)
    }

    /// The password the keychain remembers for `user` at the saved server
    /// `key`. A password that is gone (a sign-out removed it) stops the
    /// server claiming one; a keychain that did not answer changes nothing.
    async fn saved_password(&self, key: &str, user: UserId) -> Result<SecretString, FailureKind> {
        match self.flow().await.saved_password(key, user).await {
            SavedPassword::Found(p) => Ok(p),
            SavedPassword::Missing => {
                let _ = self.profiles.set_login(key, None, false);
                Err(FailureKind::SavedPasswordGone)
            }
            SavedPassword::Unreadable => Err(FailureKind::Keychain),
        }
    }

    /// The server refused the saved password of `user` at `key` (changed
    /// elsewhere): forget it, so no later launch sends it again.
    async fn forget_saved(&self, key: &str, user: UserId) {
        if self
            .profiles
            .list()
            .iter()
            .any(|s| s.key == key && s.remembered == Some(user))
        {
            let _ = self.profiles.set_login(key, None, false);
        }
        self.flow().await.drop_password(key, user).await;
    }

    /// A recovery gave `username` at `key` a new password: the one saved
    /// before it goes, whether or not a session follows.
    async fn forget_old_password(&self, key: &str, username: &str) {
        let server = self.profiles.list().into_iter().find(|s| s.key == key);
        let user = server
            .filter(|s| s.username.eq_ignore_ascii_case(username))
            .and_then(|s| s.remembered);
        if let Some(user) = user {
            self.forget_saved(key, user).await;
        }
    }

    fn cert_step(&self, e: &FlowError) -> Option<BackendStep> {
        let FlowError::Certificate(p) = e else {
            return None;
        };
        self.with(|s| s.cert = Some(p.clone()));
        Some(BackendStep::Certificate(CertPrompt {
            host: SharedString::from(p.server_key().as_str().to_owned()),
            fingerprint: SharedString::from(p.fingerprint().to_owned()),
            previous: p.previous().map(|v| SharedString::from(v.to_owned())),
        }))
    }

    /// Sends a stopped step (again).
    async fn resume(self, step: Resume) -> StepResult {
        match step {
            Resume::Kept {
                username,
                user,
                saved,
            } => self.kept_step(username, user, saved).await,
            Resume::Password { username, password } => self.password_step(username, password).await,
            Resume::LookUp => self.look_up_step().await,
            Resume::Register(registration) => self.register_step(registration).await,
            Resume::Recover {
                username,
                secret,
                new_password,
            } => self.recover_step(username, secret, new_password).await,
        }
    }

    /// The target of the attempt, with `resume` pending while its step runs.
    fn stepping(&self, resume: Resume) -> Result<Target, StepFailure> {
        self.with(|s| {
            let target = s.target.clone().ok_or(FailureKind::Address)?;
            s.resume = Some(resume);
            Ok(target)
        })
    }

    /// A failed step. It stays pending only for a certificate prompt, which
    /// resumes it; any other failure ends the attempt and clears everything
    /// pending.
    fn stopped(&self, e: &FlowError) -> StepResult {
        if let Some(prompt) = self.cert_step(e) {
            return Ok(prompt);
        }
        self.with(std::mem::take);
        Err(failure(e))
    }

    /// The kept session of an account, which asks for no code; the password
    /// remembered for it (`saved`) only when the server ended that session.
    async fn kept_step(self, username: String, user: UserId, saved: bool) -> StepResult {
        let target = self.stepping(Resume::Kept {
            username: username.clone(),
            user,
            saved,
        })?;
        let flow = self.flow().await;
        match flow.kept_session(&target, user, saved).await {
            Ok(Some(signed)) => return self.connect(signed).await,
            Ok(None) => {}
            Err(e) if e.kind() == FailureKind::Busy => return Ok(busy(&e)),
            Err(e) => return self.stopped(&e),
        }
        let found = if saved {
            self.saved_password(target.key().as_str(), user).await
        } else {
            Err(FailureKind::SignInAgain)
        };
        let password = match found {
            Ok(password) => password,
            Err(kind) => {
                self.with(std::mem::take);
                return Err(kind.into());
            }
        };
        self.with(|s| {
            s.saved_from = Some(user);
            if let Keep::Saved { auto } = s.keep {
                s.keep = Keep::Password {
                    password: password.clone(),
                    auto,
                };
            }
        });
        self.password_step(username, password).await
    }

    /// The password step. The password stays pending for a step stopped by
    /// a certificate prompt or a busy server, which resume it.
    async fn password_step(self, username: String, password: SecretString) -> StepResult {
        let target = self.stepping(Resume::Password {
            username: username.clone(),
            password: password.clone(),
        })?;
        let flow = self.flow().await;
        let e = match flow.password(&target, username, password).await {
            Ok(step) => return self.after_sign_in(step).await,
            Err(e) => e,
        };
        if e.kind() == FailureKind::Busy {
            return Ok(busy(&e));
        }
        let saved_from = self.with(|s| s.saved_from);
        let stopped = self.stopped(&e);
        match (&stopped, saved_from) {
            (Err(f), Some(user)) if f.kind == FailureKind::InvalidCredentials => {
                self.forget_saved(target.key().as_str(), user).await;
                Err(FailureKind::SavedPasswordGone.into())
            }
            _ => stopped,
        }
    }

    async fn look_up_step(self) -> StepResult {
        let target = self.stepping(Resume::LookUp)?;
        match self.flow().await.server_info(&target).await {
            Ok(info) => {
                self.with(std::mem::take);
                Ok(BackendStep::Registrations(registrations_of(&info)))
            }
            Err(e) => self.stopped(&e),
        }
    }

    async fn register_step(self, registration: Registration) -> StepResult {
        let target = self.stepping(Resume::Register(registration.clone()))?;
        match self.flow().await.register(&target, registration).await {
            Ok(RegisterStep::SignedIn(signed)) => {
                self.with(|s| s.resume = None);
                self.connect(signed).await
            }
            Ok(RegisterStep::PendingApproval) => {
                self.with(std::mem::take);
                Ok(BackendStep::PendingApproval)
            }
            Err(e) => self.stopped(&e),
        }
    }

    async fn recover_step(
        self,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepResult {
        let target = self.stepping(Resume::Recover {
            username: username.clone(),
            secret: secret.clone(),
            new_password: new_password.clone(),
        })?;
        let flow = self.flow().await;
        let name = username.clone();
        match flow.recover(&target, name, secret, new_password).await {
            Ok(signed) => {
                self.with(|s| s.resume = None);
                self.forget_old_password(target.key().as_str(), &username)
                    .await;
                self.connect(signed).await
            }
            Err(e) => {
                if e.kind() == FailureKind::RecoveredSignInRequired {
                    self.forget_old_password(target.key().as_str(), &username)
                        .await;
                }
                self.stopped(&e)
            }
        }
    }

    /// Starts an attempt at `address` that is not a sign-in with a password:
    /// nothing of it is remembered but the server and the username.
    fn begin(&self, address: String, username: Option<String>, step: Resume, cx: &App) -> StepTask {
        if self.blocked() {
            return gpui::Task::ready(Err(FailureKind::Certificate.into()));
        }
        self.deleted.store(false, Ordering::SeqCst);
        let this = self.fresh();
        self.spawn(cx, async move {
            let target = this.flow().await.target(&address);
            let target = target.map_err(|e| failure(&e))?;
            this.with(|s| {
                s.who = username.map(|u| (target.address().to_owned(), u));
                s.target = Some(target);
            });
            this.resume(step).await
        })
    }

    async fn after_sign_in(self, step: SignInStep) -> StepResult {
        self.with(|s| s.resume = None);
        match step {
            SignInStep::NeedsTotp(challenge) => {
                self.with(|s| s.totp = Some(challenge));
                Ok(BackendStep::NeedsTotp)
            }
            SignInStep::SignedIn(signed) => self.connect(signed).await,
        }
    }

    /// `connect` after a completed sign-in. A failure other than a sign-out
    /// still running ends the attempt: nothing stays pending and the screen
    /// starts over from the form.
    async fn connect(self, signed: SignedIn) -> StepResult {
        let Some(target) = self.with(|s| s.target.clone()) else {
            return Err(FailureKind::Session.into());
        };
        let flow = self.flow().await;
        // Until the account is saved, nothing an earlier log out left behind
        // is removed.
        let _saving = self.removals.read().await;
        let codes_left = signed.recovery_codes_remaining;
        let remembered = self.keeps(&target, signed.user.as_ref().map(|u| u.id));
        match flow
            .connect(&self.client, &target, signed, remembered)
            .await
        {
            Ok(done) => {
                let mut notes: Vec<_> = codes_left
                    .map(SignInNote::RecoveryCodesLeft)
                    .into_iter()
                    .collect();
                let Pending { who, keep, .. } = self.with(std::mem::take);
                if let Some((address, username)) = who {
                    let listed = self.remember(&target, &address, &username, done.user);
                    let key = target.key().as_str();
                    let kept = self.keep_login(&*flow, key, done.user, keep).await;
                    if !kept {
                        notes.push(SignInNote::PasswordNotSaved);
                    }
                    match listed {
                        // Accounts that no longer fit leave nothing behind.
                        Ok(dropped) if !dropped.is_empty() => {
                            flow.forget_accounts(key, &dropped).await;
                        }
                        Ok(_) => {}
                        // A server that is not listed could never be removed:
                        // its sign-in lasts this run only.
                        Err(()) => {
                            if let Some(user) = done.user {
                                flow.keep_for_run(key, user).await;
                            }
                        }
                    }
                }
                if !done.has_keychain {
                    notes.push(SignInNote::NoKeychain);
                }
                self.live
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Live {
                        key: target.key().as_str().to_owned(),
                        session: done.session,
                        user: done.user,
                    });
                Ok(BackendStep::Connected(SignedInfo {
                    session: done.session,
                    server: done.server.into(),
                    user_name: done.user_name.map(Into::into),
                    user: done.user,
                    last_channel: done.last_channel,
                    notes,
                    drafts: done.drafts,
                }))
            }
            Err(retry) => {
                let Retry { state, error } = *retry;
                if error.kind() == FailureKind::SignOutPending {
                    // A kept session may be the one that is signing out: the
                    // retry asks about it again.
                    if !state.kept {
                        self.with(|s| s.signed = Some(state));
                    }
                    return Ok(BackendStep::SigningOut);
                }
                self.with(|s| *s = Pending::default());
                Ok(BackendStep::NotConnected(error.kind()))
            }
        }
    }
}

impl ConnectBackend for ClientConnect {
    fn sign_in(&self, request: SignInRequest, cx: &mut App) -> StepTask {
        if self.blocked() {
            return gpui::Task::ready(Err(FailureKind::Certificate.into()));
        }
        self.deleted.store(false, Ordering::SeqCst);
        let this = self.fresh();
        self.spawn(cx, async move {
            let target = this
                .flow()
                .await
                .target(&request.address)
                .map_err(|e| failure(&e))?;
            let SignInRequest {
                username,
                password,
                use_saved,
                remember,
                auto_login: auto,
                ..
            } = request;
            let (step, keep) = if use_saved {
                let user = this
                    .remembered(target.key().as_str(), &username)
                    .ok_or(FailureKind::SavedPasswordGone)?;
                let username = username.clone();
                let step = Resume::Kept {
                    username,
                    user,
                    saved: true,
                };
                (step, Keep::Saved { auto })
            } else {
                let step = Resume::Password {
                    username: username.clone(),
                    password: password.clone(),
                };
                (step, Keep::Password { password, auto })
            };
            this.with(|s| {
                s.who = Some((target.address().to_owned(), username));
                s.target = Some(target);
                s.keep = if remember { keep } else { Keep::Nothing };
            });
            this.resume(step).await
        })
    }

    fn come_back(&self, key: &str, user: Option<UserId>, cx: &mut App) -> StepTask {
        if self.blocked() {
            return gpui::Task::ready(Err(FailureKind::Certificate.into()));
        }
        self.deleted.store(false, Ordering::SeqCst);
        let (this, key) = (self.fresh(), key.to_owned());
        self.spawn(cx, async move {
            let server = this.profiles.list().into_iter().find(|s| s.key == key);
            // Without a user: the remembered account, else the last one.
            let user = user.or_else(|| {
                let server = server.as_ref()?;
                server.remembered.or(server.accounts.last().copied())
            });
            let (Some(server), Some(user)) = (server, user) else {
                return Err(FailureKind::SignInAgain.into());
            };
            let target = this.flow().await.target(&server.address);
            let target = target.map_err(|e| failure(&e))?;
            this.with(|s| {
                s.target = Some(target);
                s.who = Some((server.address, server.username.clone()));
                s.keep = Keep::AsItWas;
            });
            this.resume(Resume::Kept {
                username: server.username,
                user,
                saved: server.remembered == Some(user),
            })
            .await
        })
    }

    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask {
        let this = self.current();
        self.spawn(cx, async move {
            let Some(challenge) = this.with(|s| s.totp.take()) else {
                return Err(FailureKind::Session.into());
            };
            let flow = this.flow().await;
            match flow.totp(challenge, code).await {
                Ok(step) => this.after_sign_in(step).await,
                Err(retry) => {
                    let Retry { state, error } = *retry;
                    this.with(|s| s.totp = Some(state));
                    Err(failure(&error))
                }
            }
        })
    }

    fn look_up(&self, address: &str, cx: &mut App) -> StepTask {
        self.begin(address.to_owned(), None, Resume::LookUp, cx)
    }

    fn registrations(&self, address: &str, cx: &mut App) -> gpui::Task<Option<Registrations>> {
        if self.blocked() {
            return gpui::Task::ready(None);
        }
        let (this, address) = (self.clone(), address.to_owned());
        let task = spawn_tokio(cx, async move {
            let flow = this.flow().await;
            let target = flow.target(&address).ok()?;
            let info = flow.server_info(&target).await.ok()?;
            Some(registrations_of(&info))
        });
        cx.background_executor()
            .spawn(async move { task.await.ok().flatten() })
    }

    fn register(&self, form: RegisterForm, cx: &mut App) -> StepTask {
        let RegisterForm {
            address,
            username,
            password,
            invite,
        } = form;
        let step = Resume::Register(Registration {
            username: username.clone(),
            password,
            invite,
        });
        self.begin(address, Some(username), step, cx)
    }

    fn recover(&self, form: RecoverForm, cx: &mut App) -> StepTask {
        let RecoverForm {
            address,
            username,
            secret,
            new_password,
        } = form;
        let step = Resume::Recover {
            username: username.clone(),
            secret,
            new_password,
        };
        self.begin(address, Some(username), step, cx)
    }

    fn trust_certificate(&self, fingerprint: SharedString, cx: &mut App) -> StepTask {
        let this = self.current();
        self.spawn(cx, async move {
            // Only the certificate the user saw is pinned.
            let cert = this.with(|s| s.cert.take_if(|c| c.fingerprint() == fingerprint.as_ref()));
            let Some(cert) = cert else {
                this.with(|s| *s = Pending::default());
                return Err(FailureKind::Certificate.into());
            };
            if let Err(e) = this.flow().await.trust(&cert) {
                this.with(|s| *s = Pending::default());
                return Err(failure(&e));
            }
            match this.with(|s| s.resume.take()) {
                Some(step) => this.resume(step).await,
                None => Err(FailureKind::Certificate.into()),
            }
        })
    }

    fn retry_connect(&self, cx: &mut App) -> StepTask {
        let this = self.current();
        self.spawn(cx, async move {
            match this.with(|s| (s.signed.take(), s.resume.take())) {
                (Some(signed), _) => this.connect(signed).await,
                (None, Some(step)) => this.resume(step).await,
                (None, None) => Err(FailureKind::Session.into()),
            }
        })
    }

    fn abandon(&self) {
        let attempt = self.newest();
        if attempt.idle() {
            *attempt.lock() = Pending::default();
        }
    }

    fn letting_go(&self) -> Box<dyn FnOnce(&mut App)> {
        let this = self.current();
        Box::new(move |cx| {
            if !this.attempt.idle() {
                return;
            }
            let left = this.with(std::mem::take);
            // A sign-in that waited to connect: the server ends its session.
            if let (Some(target), Some(signed)) = (left.target, left.signed) {
                spawn_tokio(cx, async move {
                    this.flow().await.end_session(&target, signed).await;
                })
                .detach();
            }
        })
    }

    fn saved_servers(&self) -> Vec<SavedServer> {
        self.profiles.list()
    }

    fn forget_server(&self, key: &str, cx: &mut App) {
        let Some(server) = self.profiles.forget(key) else {
            return;
        };
        ServerPictures::remove(key, cx);
        if let Some(hash) = server.icon.clone() {
            self.drop_icon(key, hash, cx);
        }
        let sessions: Vec<SessionId> = {
            let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            let (gone, kept) = std::mem::take(&mut *live)
                .into_iter()
                .partition(|l: &Live| l.key == key);
            *live = kept;
            gone.into_iter().map(|l| l.session).collect()
        };
        let this = self.clone();
        let name = server.shown_name().to_owned();
        let removal = async move {
            let mut whole = true;
            for session in sessions {
                let report = this.client.teardown(session, TeardownKind::Forget).await;
                if report.cleanup_failed || report.logout_failed {
                    tracing::warn!(?report, "a removed server was not signed out of in full");
                    whole = false;
                }
            }
            let mut accounts = server.accounts.clone();
            for u in server.remembered.iter().chain(&server.unremoved) {
                if !accounts.contains(u) {
                    accounts.push(*u);
                }
            }
            if !accounts.is_empty() {
                let flow = this.flow().await;
                if !flow.forget_accounts(&server.key, &accounts).await {
                    tracing::warn!("a removed server's keychain entries were not all deleted");
                    whole = false;
                }
            }
            let note = (!whole).then_some(SignInNote::ServerNotCleared);
            note.into_iter().collect()
        };
        show_notes(name, removal, cx);
    }

    fn saved_file_notices(&self) -> Vec<SavedFileNotice> {
        self.notices.to_vec()
    }

    fn account_deleted(&self) -> bool {
        self.deleted.load(Ordering::SeqCst)
    }

    fn add_server(&self, name: &str, address: &str) -> Result<String, ProfileError> {
        self.profiles.add(name, address)
    }

    fn set_auto_login(&self, key: &str, on: bool) -> bool {
        self.profiles.set_auto_login(key, on).unwrap_or(false)
    }

    fn take_auto_connect(&self) -> Option<String> {
        if self.blocked() || self.auto_taken.swap(true, Ordering::SeqCst) {
            return None;
        }
        self.profiles.auto_login().map(|s| s.key)
    }

    fn return_auto_connect(&self) {
        self.auto_taken.store(false, Ordering::SeqCst);
    }

    fn import_offer(&self, cx: &mut App) -> gpui::Task<Vec<ImportServer>> {
        if self.import.is_none() {
            return gpui::Task::ready(Vec::new());
        }
        let slot = Arc::clone(&self.found);
        cx.background_executor().spawn(async move {
            let found = ImportSource::discover()
                .map(|s| s.read())
                .unwrap_or_default();
            let offer = found.servers.iter().map(import_server).collect();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
            offer
        })
    }

    fn import_answered(&self) -> bool {
        self.import.as_ref().is_none_or(ImportTarget::answered)
    }

    fn import_now(&self, cx: &mut App) -> Option<ImportDone> {
        let target = self.import.as_ref()?;
        let found = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let before: Vec<String> = self.profiles.list().into_iter().map(|s| s.key).collect();
        let report = target.apply(&found);
        crate::notifications::levels_changed(cx);
        self.client.peer_volumes_imported();
        let mut done = import_rows(&found.servers, &before, &report.servers.added_keys);
        done.pins_missed = pins_missed(&report.issues);
        done.settings = report.settings;
        Some(done)
    }

    fn decline_import(&self) {
        if let Some(target) = &self.import {
            target.decline();
        }
    }

    fn check_health(&self, address: &str, cx: &mut App) -> gpui::Task<ServerHealth> {
        let (this, address) = (self.clone(), address.to_owned());
        let asked = address.clone();
        let task = spawn_tokio(cx, async move { this.flow().await.health(&address).await });
        let (this, address) = (self.clone(), asked);
        cx.spawn(async move |cx| {
            let (health, info) = task.await.unwrap_or((ServerHealth::Unreachable, None));
            if let Some(info) = info {
                this.learn(&address, &info, cx);
            }
            health
        })
    }
}

fn registrations_of(info: &ServerInfo) -> Registrations {
    Registrations {
        mode: info.registration_mode,
        retention_days: info.retention.map(|r| r.messages_days),
    }
}

fn import_server(s: &SavedServer) -> ImportServer {
    ImportServer {
        key: SharedString::from(s.key.clone()),
        name: SharedString::from(s.name.clone()),
        address: SharedString::from(s.address.clone()),
    }
}

/// Whether any certificate or voice pins were not read or not kept.
fn pins_missed(issues: &[(ImportPart, ImportIssue)]) -> bool {
    issues
        .iter()
        .any(|(part, _)| matches!(part, ImportPart::CertPins | ImportPart::PeerPins))
}

/// Each offered server and what the import did with it: added, already
/// saved before, or neither (the list was full or not saved this run).
fn import_rows(offered: &[SavedServer], before: &[String], added: &[String]) -> ImportDone {
    let rows = offered
        .iter()
        .map(|s| {
            let state = if added.contains(&s.key) {
                ImportRowState::Imported
            } else if before.contains(&s.key) {
                ImportRowState::AlreadyHere
            } else {
                ImportRowState::Skipped
            };
            (import_server(s), state)
        })
        .collect();
    ImportDone {
        rows,
        pins_missed: false,
        settings: 0,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::mpsc::sync_channel;
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, TestAppContext};
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::test_support::FakeSignIn;
    use owncord_client::types::{ServerRetention, SessionId};
    use owncord_client::{Client, ClientTimings};
    use owncord_testserver::pending_cert;
    use owncord_voice::UnavailableEngine;

    use super::*;

    /// Every saved file that did not load is named on the sign-in screen:
    /// unreadable voice peer pins with a notice that leaves sign-in on.
    #[test]
    fn every_unreadable_saved_file_has_a_notice() {
        use owncord_client::persistence::LoadProblem;
        let at = |doc, issue| {
            notice(&LoadProblem {
                doc,
                issue,
                path: std::path::PathBuf::from("/data/f.json"),
            })
        };
        let path = SharedString::from("/data/f.json");
        let voice = at(SavedDoc::IdentityPins, LoadIssue::Unreadable);
        assert_eq!(voice, SavedFileNotice::VoicePinsUnreadable(path.clone()));
        assert!(!voice.blocks_sign_in());
        assert_eq!(
            at(SavedDoc::Pins, LoadIssue::Unreadable),
            SavedFileNotice::PinsUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::Servers, LoadIssue::Unreadable),
            SavedFileNotice::ServersUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::IdentityPins, LoadIssue::Newer),
            SavedFileNotice::Newer(path)
        );
    }

    enum Password {
        Totp,
        SignedIn,
        Cert(&'static str),
        Fail,
        Refused,
        Busy,
    }

    #[derive(Clone)]
    enum Connect {
        Ok,
        SignOutPending,
        Fail,
    }

    /// The answer about a kept session; none is kept once these run out.
    enum Session {
        Live,
        Cert(&'static str),
        Unreachable,
        Busy,
    }

    /// The answer to a call that is not a sign-in.
    enum Account {
        Ok,
        SignedIn,
        Cert(&'static str),
        Refused,
    }

    /// Steps answered from queues; the code step is the real challenge
    /// over an endpoint that accepts any code.
    struct FakeSteps {
        flow: SignInFlow,
        sessions: Mutex<VecDeque<Session>>,
        password: Mutex<VecDeque<Password>>,
        connect: Mutex<VecDeque<Connect>>,
        trusted: Mutex<Vec<String>>,
        forgotten: Mutex<Vec<(String, Vec<i64>)>>,
        /// Passwords the password step was given.
        typed: Mutex<Vec<String>>,
        /// The fake keychain's remembered passwords.
        kept: Mutex<std::collections::HashMap<(String, i64), String>>,
        /// The fake keychain does not answer.
        locked: Mutex<bool>,
        /// What `server_info`, `register` and `recover` meet, and which was
        /// called.
        account: Mutex<VecDeque<Account>>,
        asked: Mutex<Vec<&'static str>>,
        /// What each `connect` was told about remembering the account.
        remembered: Mutex<Vec<bool>>,
        /// Sign-ins a later start was asked to remove.
        removed: Mutex<Vec<(String, i64)>>,
        /// Tokens moved out of the keychain, to last this run only.
        run_only: Mutex<Vec<(String, i64)>>,
        /// Sessions of sign-ins that never connected, ended.
        ended: Mutex<u32>,
        /// What a server says about itself with its health, and its icon.
        info: Mutex<Option<ServerInfo>>,
        icon: Mutex<Vec<u8>>,
    }

    impl FakeSteps {
        fn new(password: Vec<Password>, connect: Vec<Connect>) -> Arc<Self> {
            Arc::new(Self {
                flow: SignInFlow::in_memory(),
                sessions: Mutex::default(),
                password: Mutex::new(password.into()),
                connect: Mutex::new(connect.into()),
                trusted: Mutex::default(),
                forgotten: Mutex::default(),
                typed: Mutex::default(),
                kept: Mutex::default(),
                locked: Mutex::default(),
                account: Mutex::default(),
                asked: Mutex::default(),
                info: Mutex::default(),
                icon: Mutex::default(),
                remembered: Mutex::default(),
                removed: Mutex::default(),
                run_only: Mutex::default(),
                ended: Mutex::default(),
            })
        }
    }

    impl FakeSteps {
        fn account(&self, call: &'static str) -> Result<(), FlowError> {
            self.asked.lock().unwrap().push(call);
            match self.account.lock().unwrap().pop_front() {
                Some(Account::Ok | Account::SignedIn) => Ok(()),
                Some(Account::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                    "chat.example:443",
                    fp,
                    None,
                ))),
                Some(Account::Refused) | None => {
                    Err(owncord_client::test_support::refused_password())
                }
            }
        }

        async fn signed() -> SignedIn {
            match FakeSignIn::password_step(false).await.unwrap() {
                SignInStep::SignedIn(signed) => signed,
                SignInStep::NeedsTotp(_) => unreachable!("no code was asked for"),
            }
        }
    }

    impl SignInSteps for FakeSteps {
        fn register<'a>(
            &'a self,
            _target: &'a Target,
            _registration: Registration,
        ) -> StepFuture<'a, Result<RegisterStep, FlowError>> {
            let front = self.account.lock().unwrap();
            let signed_in = matches!(front.front(), Some(Account::SignedIn));
            drop(front);
            let answer = self.account("register");
            Box::pin(async move {
                answer?;
                Ok(if signed_in {
                    RegisterStep::SignedIn(Self::signed().await)
                } else {
                    RegisterStep::PendingApproval
                })
            })
        }

        fn recover<'a>(
            &'a self,
            _target: &'a Target,
            _username: String,
            _secret: SecretString,
            _new_password: SecretString,
        ) -> StepFuture<'a, Result<SignedIn, FlowError>> {
            let answer = self.account("recover");
            Box::pin(async move {
                answer?;
                Ok(Self::signed().await)
            })
        }

        fn server_info<'a>(
            &'a self,
            _target: &'a Target,
        ) -> StepFuture<'a, Result<ServerInfo, FlowError>> {
            let answer = self.account("server_info");
            Box::pin(async move { answer.map(|()| ServerInfo::default()) })
        }

        fn target(&self, address: &str) -> Result<Target, FlowError> {
            self.flow.target(address)
        }

        fn password<'a>(
            &'a self,
            _target: &'a Target,
            _username: String,
            password: SecretString,
        ) -> StepFuture<'a, Result<SignInStep, FlowError>> {
            use owncord_client::types::ExposeSecret as _;
            self.typed
                .lock()
                .unwrap()
                .push(password.expose_secret().to_owned());
            let next = self.password.lock().unwrap().pop_front();
            Box::pin(async move {
                match next {
                    Some(Password::Totp) => Ok(FakeSignIn::password_step(true).await.unwrap()),
                    Some(Password::SignedIn) => Ok(FakeSignIn::password_step(false).await.unwrap()),
                    Some(Password::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                        "chat.example:443",
                        fp,
                        None,
                    ))),
                    Some(Password::Refused) => {
                        Err(owncord_client::test_support::refused_password())
                    }
                    Some(Password::Busy) => Err(owncord_client::test_support::busy_server(20)),
                    Some(Password::Fail) | None => Err(FlowError::Client(ClientError::Busy)),
                }
            })
        }

        fn kept_session<'a>(
            &'a self,
            _target: &'a Target,
            _user: UserId,
            _remembered: bool,
        ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>> {
            let next = self.sessions.lock().unwrap().pop_front();
            Box::pin(async move {
                match next {
                    None => Ok(None),
                    Some(Session::Live) => Ok(Some(SignedIn {
                        kept: true,
                        ..Self::signed().await
                    })),
                    Some(Session::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                        "chat.example:443",
                        fp,
                        None,
                    ))),
                    Some(Session::Unreachable) => {
                        Err(owncord_client::test_support::unreachable_server())
                    }
                    Some(Session::Busy) => Err(owncord_client::test_support::busy_server(20)),
                }
            })
        }

        fn totp(
            &self,
            challenge: TotpChallenge,
            code: SecretString,
        ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>> {
            Box::pin(self.flow.totp(challenge, code))
        }

        fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
            self.trusted
                .lock()
                .unwrap()
                .push(pending.fingerprint().to_owned());
            Ok(())
        }

        fn connect<'a>(
            &'a self,
            _client: &'a ClientHandle,
            _target: &'a Target,
            signed: SignedIn,
            remembered: bool,
        ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>> {
            self.remembered.lock().unwrap().push(remembered);
            let next = self.connect.lock().unwrap().pop_front();
            Box::pin(async move {
                match next {
                    Some(Connect::Ok) => Ok(Connected {
                        has_keychain: true,
                        session: SessionId::new(1).unwrap(),
                        server: "chat.example:443".to_owned(),
                        user: UserId::new(7),
                        user_name: None,
                        token_saved: false,
                        last_channel: None,
                        drafts: Vec::new(),
                    }),
                    Some(Connect::SignOutPending) => Err(Box::new(Retry {
                        state: signed,
                        error: FlowError::Client(ClientError::BarrierPending),
                    })),
                    Some(Connect::Fail) | None => Err(Box::new(Retry {
                        state: signed,
                        error: FlowError::Client(ClientError::NoRuntime),
                    })),
                }
            })
        }

        fn forget_token<'a>(&'a self, _key: &'a str, _user: UserId) -> StepFuture<'a, bool> {
            Box::pin(std::future::ready(true))
        }

        fn keep_for_run<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, ()> {
            let mut run_only = self.run_only.lock().unwrap();
            run_only.push((key.to_owned(), user.get()));
            Box::pin(std::future::ready(()))
        }

        fn end_run_sessions(&self) -> StepFuture<'_, ()> {
            Box::pin(std::future::ready(()))
        }

        fn end_session<'a>(&'a self, _: &'a Target, _: SignedIn) -> StepFuture<'a, ()> {
            *self.ended.lock().unwrap() += 1;
            Box::pin(std::future::ready(()))
        }

        fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
            let mut removed = self.removed.lock().unwrap();
            removed.push((key.to_owned(), user.get()));
            Box::pin(std::future::ready(true))
        }

        fn forget_accounts<'a>(
            &'a self,
            key: &'a str,
            users: &'a [UserId],
        ) -> StepFuture<'a, bool> {
            self.forgotten
                .lock()
                .unwrap()
                .push((key.to_owned(), users.iter().map(|u| u.get()).collect()));
            Box::pin(std::future::ready(true))
        }

        fn health<'a>(&'a self, _: &'a str) -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)> {
            Box::pin(std::future::ready((
                ServerHealth::Unreachable,
                self.info.lock().unwrap().clone(),
            )))
        }

        fn server_icon<'a>(&'a self, _: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>> {
            let icon = self.icon.lock().unwrap().clone();
            Box::pin(std::future::ready(Ok(icon)))
        }

        fn saved_password<'a>(
            &'a self,
            key: &'a str,
            user: UserId,
        ) -> StepFuture<'a, SavedPassword> {
            let found = if *self.locked.lock().unwrap() {
                SavedPassword::Unreadable
            } else {
                self.kept
                    .lock()
                    .unwrap()
                    .get(&(key.to_owned(), user.get()))
                    .map_or(SavedPassword::Missing, |p| {
                        SavedPassword::Found(SecretString::from(p.clone()))
                    })
            };
            Box::pin(std::future::ready(found))
        }

        fn save_password<'a>(
            &'a self,
            key: &'a str,
            user: UserId,
            password: SecretString,
        ) -> StepFuture<'a, bool> {
            use owncord_client::types::ExposeSecret as _;
            if *self.locked.lock().unwrap() {
                return Box::pin(std::future::ready(false));
            }
            self.kept.lock().unwrap().insert(
                (key.to_owned(), user.get()),
                password.expose_secret().to_owned(),
            );
            Box::pin(std::future::ready(true))
        }

        fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
            self.kept
                .lock()
                .unwrap()
                .remove(&(key.to_owned(), user.get()));
            Box::pin(std::future::ready(true))
        }
    }

    struct Setup {
        backend: ClientConnect,
        steps: Arc<FakeSteps>,
        _client: Client,
    }

    fn setup(cx: &mut TestAppContext, steps: Arc<FakeSteps>) -> Setup {
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        let slot = RuntimeSlot::build().unwrap();
        let client = {
            let rt = slot.handle().unwrap();
            let _enter = rt.enter();
            let (engine, outputs) = UnavailableEngine::start();
            Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
        };
        cx.update(|cx| Tokio::init(cx, slot));
        let profiles = Arc::new(ProfileStore::new(None));
        let backend = ClientConnect::with_steps(client.handle(), steps.clone() as _, profiles);
        Setup {
            backend,
            steps,
            _client: client,
        }
    }

    /// Runs a step to its result (the steps run on a real runtime).
    fn run(cx: &mut TestAppContext, step: impl FnOnce(&mut App) -> StepTask) -> StepResult {
        let out = Rc::new(RefCell::new(None));
        let o = Rc::clone(&out);
        cx.update(|cx| {
            let task = step(cx);
            cx.spawn(async move |_| *o.borrow_mut() = Some(task.await))
                .detach();
        });
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        loop {
            cx.run_until_parked();
            if let Some(r) = out.borrow_mut().take() {
                return r;
            }
            assert!(Instant::now() < end, "the step did not finish");
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Runs the app until `done`, within 10 seconds.
    fn wait_for(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(Instant::now() < end, "it did not happen");
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
    }

    fn request() -> SignInRequest {
        SignInRequest {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            use_saved: false,
            remember: false,
            auto_login: false,
        }
    }

    fn remembering(auto_login: bool) -> SignInRequest {
        SignInRequest {
            remember: true,
            auto_login,
            ..request()
        }
    }

    fn saved_request() -> SignInRequest {
        SignInRequest {
            password: SecretString::from(""),
            use_saved: true,
            remember: true,
            ..request()
        }
    }

    fn nothing_pending(b: &ClientConnect) -> bool {
        b.current().with(|s| {
            s.target.is_none()
                && s.resume.is_none()
                && s.totp.is_none()
                && s.signed.is_none()
                && s.cert.is_none()
                && matches!(s.keep, Keep::Nothing)
        })
    }

    /// The code was accepted but the session did not start: the result
    /// says so (the screen returns to the form) and nothing stays pending,
    /// so no further code is sent with a used challenge.
    #[gpui::test]
    fn a_session_that_does_not_start_after_the_code_starts_over(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::Totp], vec![Connect::Fail]),
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::NeedsTotp)
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Err(FailureKind::Session.into())
        );
    }

    /// A busy server keeps the password to send it again; the retry signs
    /// in, and abandoning the wait forgets it.
    #[gpui::test]
    fn a_busy_server_gets_the_same_sign_in_again(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::Busy, Password::SignedIn, Password::Busy],
                vec![Connect::Ok],
            ),
        );
        let busy = Ok(BackendStep::Busy(Some(Duration::from_secs(20))));
        let b = s.backend.clone();
        assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.retry_connect(cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.typed.lock().unwrap(), ["password", "password"]);
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
        s.backend.abandon();
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.retry_connect(cx)),
            Err(FailureKind::Session.into())
        );
        assert_eq!(s.steps.typed.lock().unwrap().len(), 3);
    }

    /// What a server says about itself with its health names its tab and its
    /// row and gives them its icon; an icon it took away goes, and a server
    /// removed while its icon was fetched gets none.
    #[gpui::test]
    fn a_server_gets_its_own_name_and_icon(cx: &mut TestAppContext) {
        const HASH: &str = "0123456789abcdef";
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let servers = cx.update(|cx| {
            cx.new(|_| {
                let mut list = ServerList::new();
                list.signed_in(&key, &key, SessionId::new(1).unwrap());
                list
            })
        });
        let backend = s.backend.clone().naming(&servers);
        *s.steps.icon.lock().unwrap() = include_bytes!("../assets/icon-32.png").to_vec();
        let says = |icon: &str| {
            *s.steps.info.lock().unwrap() = Some(ServerInfo {
                name: "Friends".into(),
                icon: icon.into(),
                retention: (!icon.is_empty()).then_some(ServerRetention { messages_days: 30 }),
                ..ServerInfo::default()
            });
        };
        let kept = |cx: &mut TestAppContext| {
            cx.read_entity(&servers, |l, _| l.active().unwrap().retention_days)
        };
        let check = |cx: &mut TestAppContext| {
            cx.update(|cx| backend.check_health("chat.example", cx).detach());
        };
        let has = |cx: &mut TestAppContext| cx.update(|cx| ServerPictures::has(&key, HASH, cx));

        says(HASH);
        check(cx);
        wait_for(cx, has);
        let tab = cx.read_entity(&servers, |l, _| l.active().unwrap().name.to_string());
        assert_eq!(tab, "Friends");
        assert_eq!(kept(cx), Some(30), "how long it keeps messages");
        let row = backend.saved_servers().remove(0);
        assert_eq!(
            (row.shown_name(), row.icon.as_deref()),
            ("Friends", Some(HASH))
        );

        says("");
        check(cx);
        wait_for(cx, |cx| !has(cx));
        assert_eq!(backend.saved_servers()[0].icon, None);
        assert_eq!(kept(cx), None, "it no longer says");

        says(HASH);
        let info = s.steps.info.lock().unwrap().clone().unwrap();
        backend.learn("chat.example", &info, &mut cx.to_async());
        cx.update(|cx| backend.forget_server(&key, cx));
        let b = backend.clone();
        // Behind the fetch in the runtime.
        let _ = run(cx, |cx| b.look_up("chat.example", cx));
        assert!(!has(cx));
    }

    /// The user hears how many recovery codes are left, and that the password
    /// they wanted remembered was not saved.
    #[gpui::test]
    fn a_sign_in_says_what_the_user_should_know(cx: &mut TestAppContext) {
        let steps = FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::Ok, Connect::Ok, Connect::Ok],
        );
        let s = setup(cx, steps);
        let notes = |cx: &mut TestAppContext, step: &dyn Fn(&mut App) -> StepTask| {
            let Ok(BackendStep::Connected(info)) = run(cx, |cx| step(cx)) else {
                panic!("not connected");
            };
            info.notes
        };
        let b = s.backend.clone();
        assert_eq!(notes(cx, &|cx| b.sign_in(remembering(false), cx)), []);
        *s.steps.locked.lock().unwrap() = true;
        assert_eq!(
            notes(cx, &|cx| b.sign_in(remembering(false), cx)),
            [SignInNote::PasswordNotSaved]
        );
        assert_eq!(b.saved_servers()[0].remembered, None);

        let target = s.steps.target("chat.example").unwrap();
        let signed = cx.foreground_executor().block_test(FakeSteps::signed());
        b.current().with(|p| {
            p.target = Some(target);
            p.signed = Some(SignedIn {
                recovery_codes_remaining: Some(2),
                ..signed
            });
        });
        assert_eq!(
            notes(cx, &|cx| b.retry_connect(cx)),
            [SignInNote::RecoveryCodesLeft(2)]
        );
    }

    /// The question about registrations keeps nothing, and a recovery
    /// stopped by a certificate resumes as a recovery, forgets the password
    /// saved before it and leaves nothing pending.
    #[gpui::test]
    fn a_recovery_resumes_after_the_certificate(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        s.steps
            .account
            .lock()
            .unwrap()
            .extend([Account::Ok, Account::Cert("AA"), Account::Ok]);
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        s.steps
            .kept
            .lock()
            .unwrap()
            .insert((key, 7), "old password".to_owned());
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.look_up("chat.example", cx)),
            Ok(BackendStep::Registrations(_))
        ));
        assert!(nothing_pending(&s.backend));

        let form = RecoverForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            secret: SecretString::from("secret"),
            new_password: SecretString::from("new password"),
        };
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.recover(form, cx)),
            Ok(BackendStep::Certificate(_))
        ));
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.trust_certificate("AA".into(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(
            *s.steps.asked.lock().unwrap(),
            ["server_info", "recover", "recover"]
        );
        assert!(nothing_pending(&s.backend));
        assert!(kept(&s).is_empty(), "the old password is gone");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
        assert_eq!(saved[0].username, "me");
    }

    /// A registration that waits for approval, or is refused, keeps nothing.
    #[gpui::test]
    fn a_registration_without_a_session_keeps_nothing(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        s.steps
            .account
            .lock()
            .unwrap()
            .extend([Account::Ok, Account::Refused]);
        let form = || RegisterForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            invite: None,
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.register(form(), cx)),
            Ok(BackendStep::PendingApproval)
        );
        assert!(nothing_pending(&s.backend));
        assert!(s.backend.saved_servers().is_empty());
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.register(form(), cx)).is_err());
        assert!(nothing_pending(&s.backend));
    }

    /// The account is made once: while an earlier sign-out still runs only the
    /// session is tried again, never the registration.
    #[gpui::test]
    fn a_registration_is_not_sent_again_while_a_sign_out_runs(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![], vec![Connect::SignOutPending, Connect::Ok]),
        );
        s.steps.account.lock().unwrap().push_back(Account::SignedIn);
        let form = RegisterForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            invite: None,
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.register(form, cx)),
            Ok(BackendStep::SigningOut)
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.retry_connect(cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.asked.lock().unwrap(), ["register"]);
        assert!(nothing_pending(&s.backend));
    }

    /// Edge case: a recovery whose session does not start. The password saved
    /// before it is gone all the same, so no launch sends it.
    #[gpui::test]
    fn a_recovery_without_a_session_forgets_the_old_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok, Connect::Fail]),
        );
        s.steps.account.lock().unwrap().push_back(Account::Ok);
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        assert_eq!(kept(&s).len(), 1);
        let form = RecoverForm {
            address: "chat.example".to_owned(),
            username: "Me".to_owned(),
            secret: SecretString::from("secret"),
            new_password: SecretString::from("new password"),
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.recover(form, cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(kept(&s).is_empty());
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// The password stays pending only while a certificate prompt waits to
    /// resume the step.
    #[gpui::test]
    fn the_password_is_kept_only_for_a_certificate_prompt(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::Fail, Password::Cert("AA")], vec![]),
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Err(FailureKind::Session.into())
        );
        assert!(
            s.backend.current().with(|p| p.resume.is_none()),
            "cleared on failure"
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Certificate(_))
        ));
        assert!(
            s.backend.current().with(|p| p.resume.is_some()),
            "kept to resume"
        );
    }

    /// Trust pins only the certificate the prompt showed; a different
    /// fingerprint pins nothing and drops the pending sign-in.
    #[gpui::test]
    fn only_the_certificate_shown_is_trusted(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![
                    Password::Cert("AA"),
                    Password::Cert("AA"),
                    Password::SignedIn,
                ],
                vec![Connect::Ok],
            ),
        );
        let b = s.backend.clone();
        let Ok(BackendStep::Certificate(prompt)) = run(cx, |cx| b.sign_in(request(), cx)) else {
            panic!("a certificate prompt");
        };
        assert_eq!(prompt.fingerprint.as_ref(), "AA");
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.trust_certificate("BB".into(), cx)),
            Err(FailureKind::Certificate.into())
        );
        assert!(s.steps.trusted.lock().unwrap().is_empty());
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Certificate(_))
        ));
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.trust_certificate("AA".into(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.trusted.lock().unwrap(), ["AA"]);
        assert!(nothing_pending(&s.backend));
    }

    /// A server saved by a sign-in remembers the account, and removing it
    /// clears that account's keychain entries.
    #[gpui::test]
    fn the_token_outlives_the_run_only_with_remember(cx: &mut TestAppContext) {
        let passwords = vec![Password::SignedIn, Password::SignedIn];
        let s = setup(
            cx,
            FakeSteps::new(passwords, vec![Connect::Ok, Connect::Ok]),
        );
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(request(), cx)).is_ok());
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        assert_eq!(*s.steps.remembered.lock().unwrap(), [false, true]);
    }

    #[gpui::test]
    fn a_log_out_left_over_is_removed_at_the_next_start(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let user = UserId::new(7).unwrap();
        let key = s.backend.profiles.add("Chat", "chat.example").unwrap();
        s.backend.profiles.set_unremoved(&key, user, true).unwrap();
        let b = s.backend.clone();
        cx.update(|cx| b.retry_removals(cx));
        wait_for(cx, |_| s.backend.saved_servers()[0].unremoved.is_empty());
        assert_eq!(*s.steps.removed.lock().unwrap(), [(key, 7)]);
    }

    /// Edge case: a second sign-in starts while the first is still running.
    /// Each keeps its own pending state, and the next step goes on with the
    /// newest.
    #[gpui::test]
    fn a_newer_attempt_does_not_share_state_with_the_older(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let older = s.backend.fresh();
        older.with(|p| p.saved_from = UserId::new(1));
        let newer = s.backend.fresh();
        newer.with(|p| p.saved_from = UserId::new(2));
        assert_eq!(older.with(|p| p.saved_from), UserId::new(1));
        assert_eq!(s.backend.current().with(|p| p.saved_from), UserId::new(2));
        s.backend.abandon();
        assert_eq!(older.with(|p| p.saved_from), UserId::new(1));
    }

    #[gpui::test]
    fn a_step_that_still_runs_keeps_its_state(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let attempt = s.backend.fresh();
        attempt.with(|p| p.saved_from = UserId::new(1));
        let running = Running::start(s.backend.newest());
        s.backend.abandon();
        cx.update(|cx| (s.backend.letting_go())(cx));
        assert_eq!(attempt.with(|p| p.saved_from), UserId::new(1));
        drop(running);
        s.backend.abandon();
        assert_eq!(attempt.with(|p| p.saved_from), None);
    }

    /// A sign-in that waits to connect when its screen goes ends its session.
    #[gpui::test]
    fn a_waiting_sign_in_that_is_let_go_ends_its_session(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::SignOutPending]),
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::SigningOut)
        ));
        cx.update(|cx| (s.backend.letting_go())(cx));
        wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 1);
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.retry_connect(cx)).is_err());
    }

    /// The password was to be remembered and could not be saved: the token
    /// does not stay in the keychain either.
    #[gpui::test]
    fn a_password_that_is_not_saved_leaves_no_token_behind(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        *s.steps.locked.lock().unwrap() = true;
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        let key = s.backend.saved_servers()[0].key.clone();
        assert_eq!(*s.steps.run_only.lock().unwrap(), [(key, 7)]);
    }

    #[gpui::test]
    fn removing_a_saved_server_clears_its_accounts(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        let saved = s.backend.saved_servers();
        assert_eq!(saved.len(), 1);
        let key = saved[0].key.clone();
        assert_eq!(saved[0].accounts, [UserId::new(7).unwrap()]);

        let b = s.backend.clone();
        cx.update(|cx| b.forget_server(&key, cx));
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        while s.steps.forgotten.lock().unwrap().is_empty() {
            assert!(Instant::now() < end, "the keychain step did not run");
            cx.run_until_parked();
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
        assert_eq!(*s.steps.forgotten.lock().unwrap(), [(key, vec![7])]);
        assert!(s.backend.saved_servers().is_empty());
        assert!(s.backend.live.lock().unwrap().is_empty());
    }

    /// Log out forgets this account's saved password and Auto connect
    /// and ends the session; edge case: a second press (the session is no
    /// longer live) changes nothing.
    #[gpui::test]
    fn log_out_forgets_the_saved_sign_in_once(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx))
        else {
            panic!("not connected");
        };
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(7));
        assert!(saved[0].auto_login);
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].key, key);
        assert_eq!(saved[0].remembered, None);
        assert!(!saved[0].auto_login);
        assert!(s.backend.live.lock().unwrap().is_empty());
        // The server stays in the list; a second press finds nothing.
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
        cx.run_until_parked();
    }

    /// Edge case: another account's saved password for the same server is
    /// not this log out's to forget.
    #[gpui::test]
    fn log_out_keeps_another_accounts_saved_sign_in(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx))
        else {
            panic!("not connected");
        };
        s.backend
            .profiles
            .set_login(&key, UserId::new(9), true)
            .unwrap();
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(9));
        assert!(saved[0].auto_login);
        assert!(s.backend.live.lock().unwrap().is_empty());
        cx.run_until_parked();
    }

    fn finish(
        cx: &mut TestAppContext,
        b: &ClientConnect,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        let step = async move {
            work.await;
            Err(FailureKind::Session.into())
        };
        let _ = run(cx, |cx| b.spawn(cx, step));
    }

    /// The remembered password follows a password change, unless a log out
    /// came first: then the new one must not stay behind.
    #[gpui::test]
    fn a_new_password_is_remembered_until_a_log_out(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(remembering(true), cx));
        let Ok(BackendStep::Connected(info)) = step else {
            panic!("not connected");
        };
        let hooks = b.account_hooks(info.session).unwrap();
        let h = Arc::clone(&hooks);
        finish(cx, &b, async move {
            h.password_changed(&SecretString::from("changed")).await;
            h.username_changed("me.too").await;
        });
        let passwords: Vec<_> = kept(&s).into_iter().map(|(_, p)| p).collect();
        assert_eq!(passwords, ["changed"]);
        let saved = b.saved_servers().remove(0);
        assert_eq!(
            (saved.username.as_str(), saved.auto_login),
            ("me.too", true)
        );

        finish(cx, &b, async move {
            // Signing out everywhere ends this sign-in as a log out does.
            hooks.signed_out().await;
            hooks.password_changed(&SecretString::from("late")).await;
        });
        assert_eq!(b.saved_servers()[0].remembered, None);
        assert!(kept(&s).iter().all(|(_, p)| p != "late"));
        assert!(b.account_hooks(info.session).is_none());
    }

    #[gpui::test]
    fn a_deleted_account_leaves_its_server_and_says_so_once(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn, Password::Fail], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(remembering(true), cx));
        let Ok(BackendStep::Connected(info)) = step else {
            panic!("not connected");
        };
        let hooks = b.account_hooks(info.session).unwrap();
        assert!(!b.account_deleted());
        finish(cx, &b, async move { hooks.deleted().await });
        assert!(b.account_deleted());
        let saved = b.saved_servers().remove(0);
        assert_eq!((saved.remembered, saved.auto_login), (None, false));
        assert!(saved.username.is_empty() && saved.accounts.is_empty());
        let forgotten = s.steps.forgotten.lock().unwrap().clone();
        assert_eq!(forgotten, [("chat.example".to_owned(), vec![7])]);
        let _ = run(cx, |cx| b.sign_in(request(), cx));
        assert!(!b.account_deleted(), "the next attempt clears it");
    }

    fn kept(s: &Setup) -> Vec<((String, i64), String)> {
        let mut v: Vec<_> = s.steps.kept.lock().unwrap().clone().into_iter().collect();
        v.sort();
        v
    }

    /// Remember password keeps the password only once the session started,
    /// a later sign-in can use it without typing, and clearing the tick box
    /// forgets it. Auto connect is handed out once per run.
    #[gpui::test]
    fn a_remembered_password_signs_in_until_the_box_is_cleared(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![
                    Password::Totp,
                    Password::SignedIn,
                    Password::SignedIn,
                    Password::SignedIn,
                ],
                vec![Connect::Fail, Connect::Ok, Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::NeedsTotp)
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(kept(&s).is_empty(), "no session, nothing remembered");
        assert!(nothing_pending(&s.backend));
        assert_eq!(s.backend.take_auto_connect(), None);

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(7));
        assert!(saved[0].auto_login);
        assert!(
            nothing_pending(&s.backend),
            "the password left with the session"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(
            s.steps.typed.lock().unwrap().last().map(String::as_str),
            Some("password"),
            "the saved password was sent"
        );
        assert!(
            !s.backend.saved_servers()[0].auto_login,
            "Auto connect was not ticked this time"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert!(kept(&s).is_empty(), "a cleared box forgets the password");
        assert_eq!(s.backend.saved_servers()[0].remembered, None);
    }

    /// While the server still accepts the kept session, a saved sign-in sends
    /// no password: the remembered one stays, Auto connect follows the box,
    /// and a cleared Remember box forgets it.
    #[gpui::test]
    fn a_kept_session_signs_in_without_the_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn],
                vec![Connect::Ok, Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let sign_in = |cx: &mut TestAppContext, request| {
            let b = s.backend.clone();
            let step = run(cx, |cx| b.sign_in(request, cx));
            assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
            assert!(nothing_pending(&s.backend));
        };
        sign_in(cx, remembering(false));
        s.steps
            .sessions
            .lock()
            .unwrap()
            .extend([Session::Live, Session::Live]);

        sign_in(
            cx,
            SignInRequest {
                auto_login: true,
                ..saved_request()
            },
        );
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
        let saved = s.backend.saved_servers();
        assert_eq!(
            (saved[0].remembered, saved[0].auto_login),
            (UserId::new(7), true)
        );

        sign_in(
            cx,
            SignInRequest {
                remember: false,
                ..saved_request()
            },
        );
        assert!(kept(&s).is_empty(), "a cleared box forgets the password");
        assert_eq!(s.backend.saved_servers()[0].remembered, None);
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");
    }

    /// Without an answer about the kept session the password stays home: a
    /// server that cannot be reached ends the attempt, a certificate prompt
    /// and a busy server ask about the same session again. Only a session
    /// the server ended falls back to the saved password.
    #[gpui::test]
    fn an_unanswered_kept_session_never_sends_the_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        s.steps.sessions.lock().unwrap().extend([
            Session::Unreachable,
            Session::Cert("AA"),
            Session::Busy,
        ]);

        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::Unreachable.into())
        );
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert!(matches!(step, Ok(BackendStep::Certificate(_))), "{step:?}");
        let b = s.backend.clone();
        let step = run(cx, |cx| b.trust_certificate("AA".into(), cx));
        assert_eq!(step, Ok(BackendStep::Busy(Some(Duration::from_secs(20)))));
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

        let b = s.backend.clone();
        let step = run(cx, |cx| b.retry_connect(cx));
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        assert_eq!(
            s.steps.typed.lock().unwrap().len(),
            2,
            "the session had ended"
        );
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
    }

    /// Edge case: a kept session that meets its own running sign-out. The
    /// retry asks about it again instead of connecting with it, and nothing
    /// is remembered that the sign-out removed.
    #[gpui::test]
    fn a_kept_session_that_is_signing_out_is_not_used(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn],
                vec![Connect::Ok, Connect::SignOutPending, Connect::Ok],
            ),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert_eq!(step, Ok(BackendStep::SigningOut));

        s.steps.kept.lock().unwrap().clear();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.retry_connect(cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert_eq!(s.steps.connect.lock().unwrap().len(), 1, "not connected");
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

        // The sign-out finished while the sign-in connected.
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let key = s.backend.saved_servers()[0].key.clone();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// UI-46: coming back to a server uses the kept session and changes
    /// nothing that was remembered. Once that session is over, only a
    /// remembered password is sent; without one the user is asked.
    #[gpui::test]
    fn coming_back_keeps_the_sign_in_choices(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok; 3],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let back = |cx: &mut TestAppContext| {
            let (b, key) = (s.backend.clone(), key.clone());
            run(cx, |cx| b.come_back(&key, UserId::new(7), cx))
        };
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        for typed in [1, 2] {
            let step = back(cx);
            assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
            assert_eq!(s.steps.typed.lock().unwrap().len(), typed);
            let saved = &s.backend.saved_servers()[0];
            assert_eq!((saved.remembered, saved.auto_login), (UserId::new(7), true));
            assert_eq!(kept(&s), [((key.clone(), 7), "password".to_owned())]);
        }

        s.backend.profiles.set_login(&key, None, false).unwrap();
        assert_eq!(back(cx), Err(FailureKind::SignInAgain.into()));
        assert_eq!(s.steps.typed.lock().unwrap().len(), 2, "nothing sent");
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.come_back("gone:443", UserId::new(7), cx)),
            Err(FailureKind::SignInAgain.into())
        );
    }

    /// Closing a server's session keeps the server and its sign-in; removing
    /// the server takes both away.
    #[gpui::test]
    fn a_closed_server_stays_saved_and_a_removed_one_goes(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok; 2],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let session = SessionId::new(1).unwrap();
        let sign_in = |cx: &mut TestAppContext| {
            let b = s.backend.clone();
            assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        };
        sign_in(cx);
        cx.update(|cx| s.backend.close_server(session, cx));
        cx.run_until_parked();
        assert!(s.backend.live.lock().unwrap().is_empty());
        assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);

        sign_in(cx);
        cx.update(|cx| s.backend.remove_server(session, cx));
        cx.run_until_parked();
        assert!(s.backend.live.lock().unwrap().is_empty());
        assert!(s.backend.saved_servers().is_empty());
    }

    /// A certificate accepted while signed in is pinned as it was shown; a
    /// session that is gone by then is left alone.
    #[gpui::test]
    fn a_certificate_accepted_while_signed_in_is_pinned(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let pending = owncord_testserver::pending_cert("chat.example:443", "BB", Some("AA"));
        let session = SessionId::new(1).unwrap();
        cx.update(|cx| s.backend.trust_for_session(session, pending, cx));
        // It runs on real runtime threads, outside the test clock.
        let end = Instant::now() + Duration::from_secs(10);
        while s.steps.trusted.lock().unwrap().is_empty() && Instant::now() < end {
            std::thread::yield_now();
        }
        assert_eq!(*s.steps.trusted.lock().unwrap(), ["BB"]);
    }

    /// A saved password that is gone fails the sign-in without sending
    /// anything and stops the server claiming one; the launch sign-in is
    /// handed out once.
    #[gpui::test]
    fn a_missing_saved_password_asks_for_it(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        s.backend
            .profiles
            .remember(&key, "chat.example", "me", UserId::new(7), 0)
            .unwrap();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        assert_eq!(s.backend.take_auto_connect(), Some(key.clone()));
        assert_eq!(s.backend.take_auto_connect(), None, "once per run");
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(s.steps.typed.lock().unwrap().is_empty());
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// A failed password step with Remember ticked keeps nothing; a saved
    /// password the server refuses is forgotten so no later launch sends
    /// it again; a keyring that does not answer changes nothing.
    #[gpui::test]
    fn refused_or_unreadable_saved_passwords(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::Fail, Password::SignedIn, Password::Refused],
                vec![Connect::Ok],
            ),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Err(FailureKind::Session.into())
        );
        assert!(
            nothing_pending(&s.backend),
            "the password left with the failure"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::Connected(_))
        ));
        *s.steps.locked.lock().unwrap() = true;
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::Keychain.into())
        );
        let saved = s.backend.saved_servers();
        assert_eq!(
            (saved[0].remembered, saved[0].auto_login),
            (UserId::new(7), true)
        );
        assert_eq!(kept(&s).len(), 1, "a locked keyring keeps the password");

        *s.steps.locked.lock().unwrap() = false;
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(kept(&s).is_empty(), "a refused password is forgotten");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
        assert!(nothing_pending(&s.backend));
        assert_eq!(s.backend.take_auto_connect(), None);
    }

    /// The saved password belongs to the saved username: another username
    /// gets nothing from the keychain.
    #[gpui::test]
    fn a_saved_password_is_only_for_its_username(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(false), cx)),
            Ok(BackendStep::Connected(_))
        ));
        let other = SignInRequest {
            username: "someone".to_owned(),
            ..saved_request()
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(other, cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(s.steps.typed.lock().unwrap().len() == 1, "nothing was sent");
        assert_eq!(kept(&s).len(), 1, "and nothing was forgotten");
    }
    #[test]
    fn import_rows_mark_each_offered_server() {
        let server = |key: &str| SavedServer {
            key: key.into(),
            address: key.into(),
            name: key.into(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
            unremoved: Vec::new(),
            remembered: None,
            auto_login: false,
            external_content: None,
            own_name: String::new(),
            icon: None,
        };
        let offered = [server("a"), server("b"), server("c")];
        let done = import_rows(&offered, &["a".into()], &["b".into()]);
        let states: Vec<_> = done
            .rows
            .iter()
            .map(|(s, st)| (s.key.to_string(), *st))
            .collect();
        assert_eq!(
            states,
            vec![
                ("a".into(), ImportRowState::AlreadyHere),
                ("b".into(), ImportRowState::Imported),
                ("c".into(), ImportRowState::Skipped),
            ]
        );
        assert_eq!(done.count(ImportRowState::Imported), 1);
    }
    #[test]
    fn only_pin_issues_mark_the_import_short() {
        assert!(!pins_missed(&[]));
        assert!(!pins_missed(&[(
            ImportPart::Servers,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::CertPins,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::PeerPins,
            ImportIssue::NotSaved
        )]));
    }
}
