//! The sign-ins of one app run: the steps of an attempt with what is pending
//! between them (what a step sends again after a certificate prompt or a
//! busy server, the TOTP challenge, the signed-in token while a sign-out
//! finishes, and, with Remember password ticked, the password until the
//! session starts), when a password is saved, reused or deleted, and what
//! log out, close and "remove server" clear. None of it reaches the screen:
//! the remembered password is read from the keychain here too, so it never
//! reaches the form.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_persist::AppPaths;
use owncord_proto::payloads::ServerInfo;
use owncord_proto::{SessionId, UserId};
use owncord_transport::{PendingCert, PinStore, TransportError, Unreached};
use secrecy::SecretString;
use tokio::sync::{OnceCell, RwLock};

use super::{
    Connected, FlowError, RefusalText, Retry, SavedPassword, SecretStore, SignInFlow, SignInSteps,
    Target,
};
use crate::client::{ClientHandle, TeardownKind};
use crate::error::ClientError;
use crate::platform::deep_link::InviteInput;
use crate::platform::server_key_for;
use crate::profiles::{ProfileStore, SavedServer};
use crate::signin::{RegisterStep, Registration, SignInStep, SignedIn, TotpChallenge};
use crate::types::{FailureKind, RegistrationMode};

/// How long a session with a full command queue is left alone before it is
/// asked again to go on.
const RESUME_RETRY: Duration = Duration::from_millis(100);

/// How long a server may take at launch to say whether the kept session
/// still runs, before its tab opens without the answer.
const LAUNCH_PATIENCE: Duration = Duration::from_secs(3);

/// How often a session of the launch that starts already is looked for.
const LAUNCH_POLL: Duration = Duration::from_millis(20);

/// What the sign-in form submits.
#[derive(Debug)]
pub struct SignInForm {
    /// Server address as typed.
    pub address: String,
    /// Username.
    pub username: String,
    /// Password; empty with `use_saved`.
    pub password: SecretString,
    /// Sign in with the password the keychain remembers for this server's
    /// account instead of `password`.
    pub use_saved: bool,
    /// Remember the password once the session starts (Remember password).
    pub remember: bool,
    /// Sign in at launch from now on (Auto connect). Without `remember` only
    /// the session is kept for that.
    pub auto_login: bool,
}

/// The Remember password and Auto connect boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeepChoice {
    /// Remember the password once the session starts.
    pub remember: bool,
    /// Sign in at launch from now on. Without `remember` only the session is
    /// kept for that.
    pub auto_login: bool,
}

/// How a server takes registrations, asked before the form is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Registrations {
    /// Who may register; unknown (an older server, a failed read) asks for
    /// an invite.
    pub mode: RegistrationMode,
    /// Days messages are kept, `0` for good; `None` when not known.
    pub retention_days: Option<u32>,
}

/// Why a step failed, with the server's words when it gave any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFailure {
    /// The class of failure.
    pub kind: FailureKind,
    /// What the server said.
    pub said: Option<RefusalText>,
}

impl From<FailureKind> for StepFailure {
    fn from(kind: FailureKind) -> Self {
        Self { kind, said: None }
    }
}

/// What the user should know after a sign-in or a log out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignInNote {
    /// A recovery code was used; so many are left.
    RecoveryCodesLeft(u32),
    /// The password was to be remembered and could not be saved.
    PasswordNotSaved,
    /// The session was to be kept for the next start and could not be saved.
    SessionNotKept,
    /// The system keychain did not open.
    NoKeychain,
    /// A log out left something in the keychain or on disk.
    LogOutNotRemoved,
    /// The server did not get the log out.
    LogOutNotTold,
    /// A removed server left something behind on this PC.
    ServerNotCleared,
}

/// Where a step led.
pub enum Step {
    /// The session started, with what the user should know now.
    Connected(Box<Connected>, Vec<SignInNote>),
    /// A TOTP or recovery code is needed.
    NeedsTotp,
    /// The certificate needs confirmation; the step resumes after
    /// [`SignIns::trust_certificate`].
    Certificate(PendingCert),
    /// A sign-out of the same profile still runs; call
    /// [`SignIns::retry_connect`].
    SigningOut,
    /// The server has no room for the password check now. The step stays
    /// pending; call [`SignIns::retry_connect`] after a wait of at least
    /// this long.
    Busy(Option<Duration>),
    /// How the server takes registrations ([`SignIns::look_up`]).
    Registrations(Registrations),
    /// The account exists and waits for an admin; there is no session.
    PendingApproval,
    /// The launch signed in to this saved server just before: it has its
    /// session, and nothing was sent.
    OpenAlready(String),
    /// The password (and code) were accepted but the session did not
    /// start. Nothing stays pending: the sign-in starts over from the form.
    NotConnected(FailureKind),
}

/// The answer of one step.
pub type StepResult = Result<Step, StepFailure>;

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

fn failure(e: &FlowError) -> StepFailure {
    StepFailure {
        kind: e.kind(),
        said: e.said().cloned(),
    }
}

fn busy(e: &FlowError) -> Step {
    Step::Busy(e.said().and_then(|s| s.retry_after))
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
    /// The attempt is one of the launch: a server that gives no answer is
    /// waited for by the session.
    launch: bool,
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
    /// Sign in at launch with the session alone; a password remembered
    /// before is forgotten.
    Session,
}

impl Keep {
    fn chosen(choice: KeepChoice, password: &SecretString) -> Self {
        if choice.remember {
            return Self::Password {
                password: password.clone(),
                auto: choice.auto_login,
            };
        }
        Self::without_password(choice.auto_login)
    }

    /// What is kept with Remember password cleared.
    fn without_password(auto: bool) -> Self {
        if auto { Self::Session } else { Self::Nothing }
    }
}

/// The saved server and account a live session signed in as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Live {
    pub(crate) key: String,
    pub(crate) user: Option<UserId>,
}

/// One attempt: what it keeps, and how many of its steps run.
#[derive(Default)]
struct Attempt {
    pending: Mutex<Pending>,
    running: AtomicUsize,
    phase: Mutex<Phase>,
}

/// Whether an attempt can be cancelled. One lock decides between a cancel and
/// the start of the session: whichever comes first counts, so a cancelled
/// attempt starts no session and has nothing of one to undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    /// The server is asked who this is.
    #[default]
    SigningIn,
    /// The session starts, and its token and choices are saved. Brief.
    Connecting,
    /// The user gave up on it.
    Cancelled,
}

impl Attempt {
    fn idle(&self) -> bool {
        self.running.load(Ordering::SeqCst) == 0
    }

    /// Moves to `next`; `false` when the phase now does not allow it.
    fn enter(&self, next: Phase) -> bool {
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        let allowed = match next {
            Phase::SigningIn => *phase == Phase::Connecting,
            Phase::Connecting => *phase != Phase::Cancelled,
            Phase::Cancelled => *phase == Phase::SigningIn,
        };
        if allowed {
            *phase = next;
        }
        allowed
    }

    fn is_cancelled(&self) -> bool {
        *self.phase.lock().unwrap_or_else(PoisonError::into_inner) == Phase::Cancelled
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

/// The servers of the launch, by key.
#[derive(Default)]
struct Launches {
    /// The sign-ins still under way.
    under_way: HashMap<String, Arc<Attempt>>,
    /// The servers the user took over, also between two tries: the launch
    /// leaves them alone from then on.
    taken: HashSet<String>,
}

impl Launches {
    /// Whether `attempt` is the sign-in under way at the server `key`.
    fn is(&self, key: &str, attempt: &Arc<Attempt>) -> bool {
        (self.under_way.get(key)).is_some_and(|a| Arc::ptr_eq(a, attempt))
    }
}

/// Keeps a sign-in of the launch findable while it is under way.
struct Launching {
    sign_ins: SignIns,
    key: String,
    attempt: Arc<Attempt>,
}

impl Drop for Launching {
    fn drop(&mut self) {
        self.sign_ins.launch_over(&self.key, &self.attempt);
    }
}

/// The sign-ins of this run. Clones share everything; one made for a step
/// also holds the attempt it works on.
#[derive(Clone)]
pub struct SignIns {
    flow: Arc<OnceCell<Arc<dyn SignInSteps>>>,
    pins: Arc<PinStore>,
    pub(super) profiles: Arc<ProfileStore>,
    pub(super) client: ClientHandle,
    /// The attempt this value works on.
    attempt: Arc<Attempt>,
    /// The newest attempt. A step still running for an older one keeps its
    /// own state, so the two never mix.
    latest: Arc<Mutex<Arc<Attempt>>>,
    launches: Arc<Mutex<Launches>>,
    /// Held to remove what a log out left behind, shared by sign-ins: a
    /// removal never takes what a new one just saved.
    removals: Arc<RwLock<()>>,
    /// The last account signed in here was deleted: the sign-in screen says
    /// so until the next attempt.
    pub(super) deleted: Arc<AtomicBool>,
    /// Where account folders live (warm start, pictures); `None` keeps
    /// none.
    paths: Option<AppPaths>,
}

impl SignIns {
    /// Sign-ins over `client`, saving servers to `profiles`; the keychain
    /// opens on first use.
    #[must_use]
    pub fn new(
        client: ClientHandle,
        pins: Arc<PinStore>,
        profiles: Arc<ProfileStore>,
        paths: Option<AppPaths>,
    ) -> Self {
        Self {
            flow: Arc::new(OnceCell::new()),
            pins,
            profiles,
            client,
            attempt: Arc::default(),
            latest: Arc::default(),
            launches: Arc::default(),
            removals: Arc::default(),
            deleted: Arc::default(),
            paths,
        }
    }

    /// Sign-ins that drive `steps` instead of the flow of the app.
    #[must_use]
    pub fn with_steps(
        client: ClientHandle,
        steps: Arc<dyn SignInSteps>,
        profiles: Arc<ProfileStore>,
    ) -> Self {
        let mut sign_ins = Self::new(client, Arc::new(PinStore::new(None)), profiles, None);
        sign_ins.flow = Arc::new(OnceCell::new_with(Some(steps)));
        sign_ins
    }

    /// Forgets that the last account was deleted: a new attempt starts.
    fn starting(&self) -> Self {
        self.deleted.store(false, Ordering::SeqCst);
        self.fresh()
    }

    /// Runs `step` as a step of the newest attempt, which counts as running
    /// from this call until the result is dropped or done.
    fn run(
        &self,
        step: impl Future<Output = StepResult> + Send + 'static,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.current();
        let running = Running::start(Arc::clone(&this.attempt));
        async move {
            let result = step.await;
            // Before the look at `cancelled`: a cancel that comes now finds
            // the attempt idle and clears it itself.
            drop(running);
            if !this.attempt.is_cancelled() {
                return result;
            }
            if let Some(end) = this.clear() {
                end.await;
            }
            Err(FailureKind::Session.into())
        }
    }

    /// A sign-in from the form: with `request.use_saved` the kept session or
    /// the remembered password of `request.username`, else the password
    /// typed. Call once the saved files allow a sign-in.
    pub fn sign_in(
        &self,
        request: SignInForm,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.starting();
        self.run(async move {
            let target = this
                .flow()
                .await
                .target(&request.address)
                .map_err(|e| failure(&e))?;
            let key = target.key().as_str();
            if !this.take_over(key).await {
                return Ok(Step::OpenAlready(key.to_owned()));
            }
            let SignInForm {
                username,
                password,
                use_saved,
                remember,
                auto_login: auto,
                ..
            } = request;
            let (step, keep) = if use_saved {
                let user = this
                    .password_of(target.key().as_str(), &username)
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
                s.keep = if remember {
                    keep
                } else {
                    Keep::without_password(auto)
                };
            });
            this.resume(step).await
        })
    }

    /// Comes back to the saved server `key` as `user`, or as its remembered
    /// (else last) account.
    pub fn come_back(
        &self,
        key: &str,
        user: Option<UserId>,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let (this, key) = (self.starting(), key.to_owned());
        let taken_over = self.take_over(&key);
        self.run(async move {
            if !taken_over.await {
                return Ok(Step::OpenAlready(key));
            }
            this.back_to(key, user, false).await
        })
    }

    /// Signs in to the saved server `key` at launch, apart from the attempts
    /// of the sign-in screen and of other servers. A server that gives no
    /// answer in time gets its session all the same, when one was kept: it
    /// waits for the server. `None` when the user took over (they sign in to
    /// that server themselves, or removed it).
    pub fn launch(&self, key: &str) -> impl Future<Output = Option<StepResult>> + Send + 'static {
        let this = self.apart(Arc::default());
        let (attempt, key) = (Arc::clone(&this.attempt), key.to_owned());
        let taken = {
            let mut launches = self.launches();
            let taken = launches.taken.contains(&key);
            if !taken {
                let attempt = Arc::clone(&attempt);
                launches.under_way.insert(key.clone(), attempt);
            }
            taken
        };
        let under_way = Launching {
            sign_ins: this.clone(),
            key: key.clone(),
            attempt,
        };
        async move {
            if taken {
                return None;
            }
            // Turned off, or removed, since the launch began.
            let mut servers = this.profiles.auto_logins().into_iter();
            let server = servers.find(|s| s.key == key)?;
            let step = this.clone().back_to(key, server.remembered, true);
            let result = this.run(step).await;
            let cancelled = under_way.attempt.is_cancelled();
            // Nobody answers a code or a certificate here.
            if !matches!(result, Ok(Step::Connected(..)))
                && let Some(end) = this.clear()
            {
                end.await;
            }
            drop(under_way);
            (!cancelled).then_some(result)
        }
    }

    /// The user signs in to the server `key`, or removes it: a sign-in of
    /// the launch still under way there is cancelled by this call, and ends
    /// without a trace, and none comes after it. Run what it returns before
    /// going on: `false` when it was too late, and the server has its session
    /// by then.
    fn take_over(&self, key: &str) -> impl Future<Output = bool> + Send + use<> {
        let attempt = {
            let mut launches = self.launches();
            launches.taken.insert(key.to_owned());
            launches.under_way.get(key).cloned()
        };
        let end = attempt.map(|attempt| {
            let end = self.apart(Arc::clone(&attempt)).cancel();
            if end.is_some() {
                self.launch_over(key, &attempt);
            }
            (attempt, end)
        });
        let (this, key) = (self.clone(), key.to_owned());
        async move {
            match end {
                None => true,
                Some((_, Some(end))) => {
                    end.await;
                    true
                }
                Some((attempt, None)) => {
                    while this.launches().is(&key, &attempt) {
                        tokio::time::sleep(LAUNCH_POLL).await;
                    }
                    // Its session may not have started after all.
                    !this.client.is_signed_in_to(&key)
                }
            }
        }
    }

    /// Takes `attempt` off the sign-ins of the launch.
    fn launch_over(&self, key: &str, attempt: &Arc<Attempt>) {
        let mut launches = self.launches();
        if launches.is(key, attempt) {
            launches.under_way.remove(key);
        }
    }

    fn launches(&self) -> std::sync::MutexGuard<'_, Launches> {
        self.launches.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn back_to(self, key: String, user: Option<UserId>, launch: bool) -> StepResult {
        let this = self;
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
            s.launch = launch;
        });
        this.resume(Resume::Kept {
            username: server.username,
            user,
            saved: server.remembered == Some(user),
        })
        .await
    }

    /// Sends the TOTP or recovery code of the newest attempt.
    pub fn verify_totp(
        &self,
        code: SecretString,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.current();
        self.run(async move {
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

    /// Pins the certificate shown with `fingerprint` and sends the stopped step
    /// again.
    pub fn trust_certificate(
        &self,
        fingerprint: String,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.current();
        self.run(async move {
            // Only the certificate the user saw is pinned.
            let cert = this.with(|s| s.cert.take_if(|c| c.fingerprint() == fingerprint.as_str()));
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

    /// Sends again what waits: the signed-in session or the stopped step.
    pub fn retry_connect(&self) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.current();
        self.run(async move {
            match this.with(|s| (s.signed.take(), s.resume.take())) {
                (Some(signed), _) => this.connect(signed).await,
                (None, Some(step)) => this.resume(step).await,
                (None, None) => Err(FailureKind::Session.into()),
            }
        })
    }

    /// Starts an attempt at `address` that is not a sign-in with a password.
    fn begin(
        &self,
        address: String,
        username: Option<String>,
        step: Resume,
        keep: Keep,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let this = self.starting();
        self.run(async move {
            let target = this.flow().await.target(&address);
            let target = target.map_err(|e| failure(&e))?;
            let key = target.key().as_str();
            if username.is_some() && !this.take_over(key).await {
                return Ok(Step::OpenAlready(key.to_owned()));
            }
            this.with(|s| {
                s.who = username.map(|u| (target.address().to_owned(), u));
                s.target = Some(target);
                s.keep = keep;
            });
            this.resume(step).await
        })
    }

    /// Asks how the server at `address` takes registrations, as a step.
    pub fn look_up(&self, address: &str) -> impl Future<Output = StepResult> + Send + 'static {
        self.begin(address.to_owned(), None, Resume::LookUp, Keep::Nothing)
    }

    /// The same question outside an attempt; `None` when it got no answer.
    pub fn registrations(
        &self,
        address: String,
    ) -> impl Future<Output = Option<Registrations>> + Send + 'static {
        let this = self.clone();
        async move {
            let flow = this.flow().await;
            let target = flow.target(&address).ok()?;
            let info = flow.server_info(&target).await.ok()?;
            Some(registrations_of(&info))
        }
    }

    /// Registers an account at `address`.
    pub fn register(
        &self,
        address: String,
        registration: Registration,
        choice: KeepChoice,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let username = registration.username.clone();
        let keep = Keep::chosen(choice, &registration.password);
        self.begin(
            address,
            Some(username),
            Resume::Register(registration),
            keep,
        )
    }

    /// Recovers the account of `username` at `address` with a new password.
    pub fn recover(
        &self,
        address: String,
        username: String,
        secret: SecretString,
        new_password: SecretString,
        choice: KeepChoice,
    ) -> impl Future<Output = StepResult> + Send + 'static {
        let keep = Keep::chosen(choice, &new_password);
        let step = Resume::Recover {
            username: username.clone(),
            secret,
            new_password,
        };
        self.begin(address, Some(username), step, keep)
    }

    /// For the screen going away: run what this returns when it is gone. It
    /// drops what the attempt current now holds, and gives the call that
    /// ends the session of a sign-in that waited to connect.
    pub fn let_go(
        &self,
    ) -> impl FnOnce() -> Option<Pin<Box<dyn Future<Output = ()> + Send>>> + 'static {
        let this = self.current();
        move || {
            if !this.attempt.idle() {
                return None;
            }
            this.clear()
        }
    }

    /// Gives up on the newest attempt; `None` when its session starts
    /// already, and then the attempt goes on. A step still running goes on
    /// unseen: no session starts, nothing is remembered, and one the server
    /// made is ended. Run what this returns: it does so for a sign-in that
    /// waited to connect.
    pub fn cancel(&self) -> Option<impl Future<Output = ()> + Send + use<>> {
        if !self.newest().enter(Phase::Cancelled) {
            return None;
        }
        let end = self.let_go()();
        Some(async move {
            if let Some(end) = end {
                end.await;
            }
        })
    }

    /// Drops what this attempt holds; the call returned ends the session of
    /// a sign-in that waited to connect.
    fn clear(&self) -> Option<Pin<Box<dyn Future<Output = ()> + Send>>> {
        let left = self.with(std::mem::take);
        let (Some(target), Some(signed)) = (left.target, left.signed) else {
            return None;
        };
        let this = self.clone();
        Some(Box::pin(async move {
            this.flow().await.end_session(&target, signed).await;
        }))
    }

    /// Where a remembered sign-in is kept on this computer.
    pub fn secret_store(&self) -> impl Future<Output = SecretStore> + Send + 'static {
        let this = self.clone();
        async move { this.flow().await.secret_store().await }
    }

    /// Keeps remembered sign-ins in sealed files, when there is no keychain
    /// (KEY-4); answers where they are kept now.
    pub fn keep_in_files(&self) -> impl Future<Output = SecretStore> + Send + 'static {
        let this = self.clone();
        async move { this.flow().await.keep_in_files().await }
    }

    /// Ends the sign-ins that are not to outlive this run (at quit).
    pub async fn end_run_sessions(&self) {
        if let Some(flow) = self.flow.get() {
            flow.end_run_sessions().await;
        }
    }

    /// Removes what earlier log outs could not, once per start; `None` when
    /// nothing is left.
    pub fn retry_removals(&self) -> Option<impl Future<Output = ()> + Send + 'static> {
        let left: Vec<(String, UserId)> = (self.profiles.list().into_iter())
            .flat_map(|s| {
                let key = s.key;
                (s.unremoved.into_iter()).map(move |user| (key.clone(), user))
            })
            .collect();
        if left.is_empty() {
            return None;
        }
        let this = self.clone();
        Some(async move {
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
    }

    /// Logs out of `session` (UI-17): this account's remembered password
    /// and Auto connect for its server are cleared first, so no later
    /// launch signs in with them. The call returned tears the session down
    /// as a sign-out (its token and saved password leave the keychain and
    /// the server is told) and says what the user should know, about the
    /// server given by its key and name. `None` for a session that is not
    /// live any more (a second press).
    pub fn log_out(
        &self,
        session: SessionId,
    ) -> Option<(
        (String, String),
        impl Future<Output = Vec<SignInNote>> + Send + 'static,
    )> {
        let account = self.forget_login(session)?;
        let name = self.server_name(&account.key);
        let this = self.clone();
        Some(((account.key.clone(), name), async move {
            this.end_sign_in(session, &account).await
        }))
    }

    fn server_name(&self, key: &str) -> String {
        (self.profiles.list().iter())
            .find(|s| s.key == key)
            .map_or_else(|| key.to_owned(), |s| s.shown_name().to_owned())
    }

    /// Takes `session` off the live sign-ins and clears its account's saved
    /// sign-in; `None` when it is not live any more.
    pub(super) fn forget_login(&self, session: SessionId) -> Option<Live> {
        let account = self.client.take_sign_in(session)?;
        if self.remembers(&account)
            && let Err(e) = self.profiles.set_login(&account.key, None, false)
        {
            tracing::warn!(error = %e, "the saved sign-in was not cleared");
        }
        Some(account)
    }

    /// Whether this PC keeps the sign-in of `account`.
    fn remembers(&self, account: &Live) -> bool {
        account.user.is_some()
            && (self.profiles.list().iter())
                .any(|s| s.key == account.key && s.remembered == account.user)
    }

    /// Whether this PC remembers the password of `account` too.
    pub(super) fn remembers_password(&self, account: &Live) -> bool {
        account.user.is_some()
            && (self.profiles.list().iter())
                .any(|s| s.key == account.key && s.password_of() == account.user)
    }

    /// Turns Auto connect on or off for the saved server `key` and answers
    /// whether it is on now. An account whose password is not remembered
    /// stays signed in for as long as it is on: off, its session ends with
    /// this run; on, the session of this run is kept.
    pub fn set_auto_login(
        &self,
        key: &str,
        on: bool,
    ) -> impl Future<Output = bool> + Send + 'static {
        let server = self.profiles.list().into_iter().find(|s| s.key == key);
        let now = self.profiles.set_auto_login(key, on).unwrap_or(false);
        let (this, key) = (self.clone(), key.to_owned());
        async move {
            let Some(server) = server else { return now };
            match (server.remembered, server.accounts.last()) {
                (Some(user), _) if server.session_only && !now => {
                    this.flow().await.keep_for_run(&key, user).await;
                }
                (None, Some(&user)) if on => return this.keep_session(&key, user).await,
                _ => {}
            }
            now
        }
    }

    /// Keeps the session of `user` at `key`, which was to end with this run.
    async fn keep_session(&self, key: &str, user: UserId) -> bool {
        let flow = self.flow().await;
        if !flow.keep_session(key, user).await {
            return false;
        }
        // A log out meanwhile must not leave it behind.
        if !self.client.is_signed_in_to(key) {
            flow.forget_token(key, user).await;
            return false;
        }
        if self.profiles.set_session_login(key, user).is_err() {
            flow.keep_for_run(key, user).await;
            return false;
        }
        true
    }

    /// Ends the sign-in of `session` and returns what the user should know.
    pub(super) async fn end_sign_in(&self, session: SessionId, account: &Live) -> Vec<SignInNote> {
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

    /// Closes `session` and leaves everything saved as it is, its sign-in
    /// included: the server stays in the list and can be opened again.
    pub fn close(&self, session: SessionId) -> Option<impl Future<Output = ()> + Send + 'static> {
        self.client.take_sign_in(session)?;
        let client = self.client.clone();
        Some(async move {
            client.teardown(session, TeardownKind::SwitchServer).await;
        })
    }

    /// The saved server `session` is signed in to; `None` once it is not
    /// live.
    #[must_use]
    pub fn server_of(&self, session: SessionId) -> Option<String> {
        self.client.sign_in_of(session).map(|l| l.key)
    }

    /// Ends the sessions of the server `server`, which left the saved list,
    /// and clears what it kept on this PC; says what the user should know.
    pub fn forget_server(
        &self,
        server: SavedServer,
    ) -> impl Future<Output = Vec<SignInNote>> + Send + 'static {
        let taken_over = self.take_over(&server.key);
        let mut sessions = self.client.take_sign_ins_for(&server.key);
        let this = self.clone();
        async move {
            let mut whole = true;
            if !taken_over.await {
                sessions.extend(this.client.take_sign_ins_for(&server.key));
            }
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
        }
    }

    /// The certificate of the server at `address` when it needs the user's
    /// answer, outside an attempt; `None` when it is trusted or no server
    /// answered. Nothing of the user is sent.
    pub fn certificate_of(
        &self,
        address: String,
    ) -> impl Future<Output = Option<PendingCert>> + Send + 'static {
        let this = self.clone();
        async move {
            let flow = this.flow().await;
            let target = flow.target(&address).ok()?;
            match flow.server_info(&target).await {
                Err(FlowError::Certificate(pending)) => Some(pending),
                _ => None,
            }
        }
    }

    /// Notes the certificate an invite link the user opened names for its
    /// server: a first connection there that shows it asks no question.
    pub fn vouch(&self, invite: &InviteInput) {
        if let (Some(host), Some(cert)) = (&invite.host, &invite.cert)
            && let Some(key) = server_key_for(host)
        {
            tracing::info!("an invite link names its server's certificate");
            self.pins.vouch(&key, cert.as_str());
        }
    }

    /// Pins a certificate of [`Self::certificate_of`] the user accepted.
    pub fn trust(
        &self,
        pending: PendingCert,
    ) -> impl Future<Output = Result<(), StepFailure>> + Send + 'static {
        let this = self.clone();
        async move { this.flow().await.trust(&pending).map_err(|e| failure(&e)) }
    }

    /// Pins the certificate the user accepted while `session` waited for the
    /// answer, and lets it dial again. A pin that was not stored makes the
    /// session ask again.
    pub fn trust_for_session(
        &self,
        session: SessionId,
        pending: PendingCert,
    ) -> impl Future<Output = ()> + Send + 'static {
        let this = self.clone();
        async move {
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
        }
    }

    /// Whether the last account signed in here was deleted.
    #[must_use]
    pub fn account_deleted(&self) -> bool {
        self.deleted.load(Ordering::SeqCst)
    }

    /// A handle working on `attempt` alone: the attempts of the sign-in
    /// screen are not touched, nor touch it.
    fn apart(&self, attempt: Arc<Attempt>) -> Self {
        let mut apart = self.clone();
        apart.latest = Arc::new(Mutex::new(Arc::clone(&attempt)));
        apart.attempt = attempt;
        apart
    }

    /// A handle for a new attempt, with nothing pending.
    fn fresh(&self) -> Self {
        let mut fresh = self.clone();
        fresh.attempt = Arc::default();
        let latest = self.latest.lock();
        *latest.unwrap_or_else(PoisonError::into_inner) = Arc::clone(&fresh.attempt);
        fresh
    }

    /// A handle going on with the newest attempt.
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

    /// The sign-in flow, opened on first use.
    pub async fn flow(&self) -> Arc<dyn SignInSteps> {
        Arc::clone(
            self.flow
                .get_or_init(|| async {
                    let pins = Arc::clone(&self.pins);
                    let flow = SignInFlow::open_with_pins(pins, self.paths.clone()).await;
                    Arc::new(flow) as Arc<dyn SignInSteps>
                })
                .await,
        )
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
    /// password or Auto connect was ticked, now or when the account was
    /// saved.
    fn keeps(&self, target: &Target, user: Option<UserId>) -> bool {
        self.with(|s| match s.keep {
            Keep::Password { .. } | Keep::Saved { .. } | Keep::Session => true,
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
    /// With Auto connect alone the session is kept, when the keychain has it
    /// (`token_saved`), and no password.
    /// Returns `false` when something was to be kept and is not.
    async fn keep_login(
        &self,
        flow: &dyn SignInSteps,
        key: &str,
        user: Option<UserId>,
        keep: Keep,
        token_saved: bool,
    ) -> bool {
        if matches!(keep, Keep::AsItWas) {
            return true;
        }
        let wanted = !matches!(keep, Keep::Nothing);
        let session_only = matches!(keep, Keep::Session);
        let (saved, auto) = match (user, keep) {
            (Some(_), Keep::Session) => (token_saved, true),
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
        if let (true, Some(u)) = (!saved || session_only, user) {
            flow.drop_password(key, u).await;
        }
        let remembered = user.filter(|_| saved);
        let set = match remembered {
            Some(u) if session_only => self.profiles.set_session_login(key, u),
            _ => self.profiles.set_login(key, remembered, auto),
        };
        match set {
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

    /// The account of `username` at the saved server `key`, when its
    /// password is remembered.
    fn password_of(&self, key: &str, username: &str) -> Option<UserId> {
        let server = self.profiles.list().into_iter().find(|s| s.key == key)?;
        server.password_of().filter(|_| server.username == username)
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

    fn cert_step(&self, e: &FlowError) -> Option<Step> {
        let FlowError::Certificate(p) = e else {
            return None;
        };
        self.with(|s| s.cert = Some(p.clone()));
        Some(Step::Certificate(p.clone()))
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
        let target = self.with(std::mem::take).target;
        let mut failed = failure(e);
        // A web page instead of a server that worked before is a filter's; at
        // an address that never worked it is most likely the wrong address.
        if failed.kind == FailureKind::Unreachable(Unreached::Filtered)
            && !target.is_some_and(|t| self.has_worked(t.key().as_str()))
        {
            failed.kind = FailureKind::NotOwnCord;
        }
        Err(failed)
    }

    /// Whether a sign-in to the server `key` has worked before.
    fn has_worked(&self, key: &str) -> bool {
        (self.profiles.list().iter()).any(|s| s.key == key && s.last_connected.is_some())
    }

    /// The kept session of an account (`saved`), which asks for no code; the
    /// password remembered for it only when the server ended that session.
    /// Without one the user signs in again; the choice made stays.
    async fn kept_step(self, username: String, user: UserId, saved: bool) -> StepResult {
        let target = self.stepping(Resume::Kept {
            username: username.clone(),
            user,
            saved,
        })?;
        let flow = self.flow().await;
        let launch = self.with(|s| s.launch);
        let asked = flow.kept_session(&target, user, saved);
        let asked = if launch {
            let answer = tokio::time::timeout(LAUNCH_PATIENCE, asked).await;
            answer.unwrap_or(Err(FlowError::Transport(TransportError::Connect)))
        } else {
            asked.await
        };
        // Whatever kept the server from answering, the session waits it out.
        if launch
            && asked.is_err()
            && let Some(signed) = flow.unasked_session(&target, user, username.clone()).await
        {
            return self.connect(signed).await;
        }
        match asked {
            Ok(Some(signed)) => return self.connect(signed).await,
            Ok(None) => {}
            Err(e) if e.kind() == FailureKind::Busy => return Ok(busy(&e)),
            Err(e) => return self.stopped(&e),
        }
        let key = target.key().as_str();
        let found = if saved && self.password_of(key, &username) == Some(user) {
            self.saved_password(key, user).await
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
            // Another sign-in may have saved a new one since a cancel.
            _ if self.attempt.is_cancelled() => stopped,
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
                Ok(Step::Registrations(registrations_of(&info)))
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
                Ok(Step::PendingApproval)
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

    async fn after_sign_in(self, step: SignInStep) -> StepResult {
        self.with(|s| s.resume = None);
        match step {
            SignInStep::NeedsTotp(challenge) => {
                self.with(|s| s.totp = Some(challenge));
                Ok(Step::NeedsTotp)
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
        let user = signed.user.as_ref().map(|u| u.id);
        // Every wait comes first, while a cancel still counts.
        let ready = flow.ready(&self.client, &target, user).await;
        // Until the account is saved, nothing an earlier log out left behind
        // is removed.
        let _saving = self.removals.read().await;
        let connecting = ready && self.attempt.enter(Phase::Connecting);
        if !connecting {
            // Waiting, or cancelled: `run` ends the session then. A kept one
            // stays good for the next time.
            if !signed.kept {
                self.with(|s| s.signed = Some(signed));
            }
            return Ok(Step::SigningOut);
        }
        let codes_left = signed.recovery_codes_remaining;
        let remembered = self.keeps(&target, user);
        match flow
            .connect(&self.client, &target, signed, remembered)
            .await
        {
            Ok(done) => {
                let mut notes: Vec<_> = codes_left
                    .map(SignInNote::RecoveryCodesLeft)
                    .into_iter()
                    .collect();
                let Pending {
                    who, keep, launch, ..
                } = self.with(std::mem::take);
                let session_only = matches!(keep, Keep::Session);
                // A server that waits is saved in full, and did not connect
                // yet; one removed during its launch stays away.
                let key = target.key().as_str();
                let listed = || self.profiles.list().iter().any(|s| s.key == key);
                let who = who.filter(|_| !done.waiting && (!launch || listed()));
                if let Some((address, username)) = who {
                    let listed = self.remember(&target, &address, &username, done.user);
                    let kept = self
                        .keep_login(&*flow, key, done.user, keep, done.token_saved)
                        .await;
                    if !kept && !session_only {
                        notes.push(SignInNote::PasswordNotSaved);
                    } else if !kept && done.has_keychain {
                        // Without a keychain its own note says it all.
                        notes.push(SignInNote::SessionNotKept);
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
                self.client.note_sign_in(
                    done.session,
                    Live {
                        key: target.key().as_str().to_owned(),
                        user: done.user,
                    },
                );
                Ok(Step::Connected(Box::new(done), notes))
            }
            Err(retry) => {
                let Retry { state, error } = *retry;
                // A kept session may be the one that is signing out: the
                // retry asks about it again.
                if !state.kept {
                    self.with(|s| s.signed = Some(state));
                }
                if error.kind() == FailureKind::SignOutPending {
                    self.attempt.enter(Phase::SigningIn);
                    return Ok(Step::SigningOut);
                }
                if let Some(end) = self.clear() {
                    end.await;
                }
                Ok(Step::NotConnected(error.kind()))
            }
        }
    }
}

fn registrations_of(info: &ServerInfo) -> Registrations {
    Registrations {
        mode: info.registration_mode,
        retention_days: info.retention.map(|r| r.messages_days),
    }
}

/// What the tests of the app look into.
#[cfg(any(test, feature = "test-support"))]
impl SignIns {
    /// A new attempt, as the next sign-in makes one.
    #[must_use]
    pub fn new_attempt(&self) -> Self {
        self.fresh()
    }

    /// The newest attempt.
    #[must_use]
    pub fn newest_attempt(&self) -> Self {
        self.current()
    }

    /// Whether this attempt holds nothing.
    #[must_use]
    pub fn nothing_pending(&self) -> bool {
        self.with(|s| {
            s.target.is_none()
                && s.resume.is_none()
                && s.totp.is_none()
                && s.signed.is_none()
                && s.cert.is_none()
                && matches!(s.keep, Keep::Nothing)
        })
    }

    /// Whether a step of this attempt can be sent again.
    #[must_use]
    pub fn step_pending(&self) -> bool {
        self.with(|s| s.resume.is_some())
    }

    /// Makes this attempt hold a sign-in that waits to connect.
    pub fn hold_signed_in(&self, target: Target, signed: SignedIn) {
        self.with(|s| {
            s.target = Some(target);
            s.signed = Some(signed);
        });
    }

    /// The account whose saved password this attempt sent.
    #[must_use]
    pub fn saved_from(&self) -> Option<UserId> {
        self.with(|s| s.saved_from)
    }

    /// Sets [`Self::saved_from`].
    pub fn set_saved_from(&self, user: Option<UserId>) {
        self.with(|s| s.saved_from = user);
    }

    /// Counts a step of the newest attempt as running until the result is
    /// dropped.
    #[must_use]
    pub fn hold_step(&self) -> impl Drop {
        Running::start(self.newest())
    }
}
