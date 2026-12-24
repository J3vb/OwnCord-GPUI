//! The sign-in flow behind the sign-in screen: address, password, TOTP,
//! certificate confirmation, then `connect`, then the keychain.
//!
//! Ordering rule (section 3.5, "Sign-in after a sign-out"): the token is
//! saved to the keychain only after [`ClientHandle::connect`] returned `Ok`
//! for that profile. While a sign-out of the same profile still runs,
//! `connect` returns [`ClientError::BarrierPending`] and nothing is saved,
//! so the sign-out's step 4 can never remove the new entry. The caller
//! gets its [`SignedIn`] back and may try again (the UI shows "Signing
//! out").

mod account_hooks;
mod sign_ins;
mod steps;

pub(crate) use sign_ins::Live;
pub use sign_ins::{
    KeepChoice, Registrations, SignInForm, SignInNote, SignIns, Step, StepFailure, StepResult,
};
pub use steps::{SignInSteps, StepFuture};

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{self, AtomicBool};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use owncord_core::Warm;
use owncord_persist::AppPaths;
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::payloads::{HealthReply, RestUser, ServerInfo};
use owncord_proto::{
    ChannelId, DecodeErrorKind, PROTOCOL_EPOCH, RestErrorCode, SessionId, UserId, decode_json,
};
use owncord_text::username_input::{UsernameError, check_new_username};
use owncord_text::{PlainTextLimits, sanitize_plain};
use owncord_transport::{
    AddrError, AddrPolicy, PendingCert, PinError, PinStore, Refusal, ServerAddr, ServerKey,
    Transport, TransportError, TransportOptions, Unreached, typed_address,
};
use secrecy::{ExposeSecret as _, SecretString};

use crate::client::{AccountData, ClientHandle, ConnectParams};
use crate::error::{ClientError, SignInError};
use crate::sealed_secrets::SealedFiles;
use crate::signin::{
    KeptSession, RegisterStep, Registration, SignInApi, SignInStep, SignedIn, TotpChallenge,
    check_kept_session, recover, register, sign_in,
};
use crate::unsent::SavedDraft;
use crate::warm::WarmFiles;

/// Why a step of the flow failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FlowError {
    /// The address was refused (NET-1).
    #[error(transparent)]
    Address(#[from] AddrError),
    /// The certificate is new or changed and needs the user's decision
    /// (TLS-2, TLS-5).
    #[error("the server certificate needs confirmation")]
    Certificate(PendingCert),
    /// The request failed or the server refused it.
    #[error(transparent)]
    Transport(TransportError),
    /// The server refused a sign-in step and said why.
    #[error("{error}")]
    Refused {
        /// The refusal.
        error: TransportError,
        /// What the server said, ready to show.
        said: Box<RefusalText>,
    },
    /// A registration or recovery was sent but its answer never arrived:
    /// the server may have carried it out.
    #[error("no answer to a request that may have been carried out: {0}")]
    Unconfirmed(TransportError),
    /// The username of a new account breaks a rule; nothing was sent.
    #[error(transparent)]
    Username(#[from] UsernameError),
    /// Pinning the confirmed certificate failed.
    #[error(transparent)]
    Pin(#[from] PinError),
    /// The client refused the session.
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// Most characters of a refusal shown, as in the current client.
const MAX_REFUSAL_CHARS: usize = 200;

/// What a server said when it refused a sign-in step, sanitised for display
/// as plain text on one line. `Debug` gives sizes only (LOG-3).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RefusalText {
    /// The refusal; `None` when the server sent no text.
    pub message: Option<String>,
    /// With a ban: where the owner takes appeals.
    pub appeal_contact: Option<String>,
    /// How long the server asks to wait before the next try.
    pub retry_after: Option<Duration>,
}

impl std::fmt::Debug for RefusalText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RefusalText")
            .field("message_len", &self.message.as_ref().map(String::len))
            .field(
                "appeal_contact_len",
                &self.appeal_contact.as_ref().map(String::len),
            )
            .field("retry_after", &self.retry_after)
            .finish()
    }
}

impl From<Refusal> for RefusalText {
    fn from(r: Refusal) -> Self {
        let shown = |text: &str, max_chars| {
            let limits = PlainTextLimits {
                max_chars,
                ..PlainTextLimits::NOTICE
            };
            let text = sanitize_plain(text.trim(), limits);
            (!owncord_text::is_blank(&text)).then(|| text.into_owned())
        };
        Self {
            message: shown(&r.message, MAX_REFUSAL_CHARS),
            appeal_contact: r
                .appeal_contact
                .and_then(|c| shown(&c, PlainTextLimits::NOTICE.max_chars)),
            retry_after: r.retry_after,
        }
    }
}

/// A saved server's health line (UI-01): `GET /api/v1/health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerHealth {
    /// It answered.
    Up {
        /// Members connected now, when the server says.
        online: Option<u32>,
        /// How long the answer took.
        latency: std::time::Duration,
    },
    /// It answered that a subsystem is failing (503 `degraded`).
    Degraded,
    /// No answer, or not a health reply.
    Unreachable,
    /// Its certificate is not pinned yet (or changed): nothing was asked.
    Untrusted,
    /// It is up and speaks a newer protocol than this client.
    NeedsAppUpdate,
    /// It is up and speaks an older protocol than this client.
    NeedsServerUpdate,
}

/// What the sign-in screen tells the user about a [`FlowError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailureKind {
    /// The address is not a server address.
    Address,
    /// The certificate needs (or failed) confirmation.
    Certificate,
    /// Wrong username, password or code.
    InvalidCredentials,
    /// The server asked us to slow down.
    RateLimited,
    /// The server has no room for another password check now: the same
    /// request can be sent again after a short wait.
    Busy,
    /// The server does not let this account or person in (banned, waiting
    /// for approval, registration closed): [`FlowError::said`] has its words.
    Refused,
    /// The server took a field as invalid, such as a weak password.
    InvalidInput,
    /// The invite is not valid, or the username is taken (one answer for
    /// both, by design).
    RegistrationRejected,
    /// The server accepts no new accounts for now.
    RegistrationPaused,
    /// The recovery worked but no session started: sign in with the new
    /// password. The recovery secret is spent.
    RecoveredSignInRequired,
    /// The answer to a registration or recovery was lost; it may have
    /// worked. Signing in tells.
    Unconfirmed,
    /// The server itself did not answer.
    Unreachable(Unreached),
    /// The server failed the request.
    Server,
    /// The server is there but cannot do this now (500 to 599).
    Unavailable,
    /// Something that is no OwnCord server answers at the address.
    NotOwnCord,
    /// The answer is not one this version knows.
    Unreadable,
    /// A sign-out of the same profile still runs; try again.
    SignOutPending,
    /// The session could not start.
    Session,
    /// The saved password is no longer in the keychain.
    SavedPasswordGone,
    /// The session to come back to is over and no password is saved.
    SignInAgain,
    /// The keychain did not answer (locked, or no Secret Service).
    Keychain,
}

/// What the keychain answered for a remembered password.
#[derive(Debug)]
pub enum SavedPassword {
    /// The password.
    Found(SecretString),
    /// No entry: it was removed (a sign-out) or never written.
    Missing,
    /// The keychain failed or timed out; the entry may still be there.
    Unreadable,
}

impl FlowError {
    /// The kind of failure, for the message shown.
    pub fn kind(&self) -> FailureKind {
        match self {
            Self::Address(_) => FailureKind::Address,
            Self::Certificate(_) | Self::Pin(_) => FailureKind::Certificate,
            // Every refusal of an OwnCord server says why, so one without a
            // word is somebody else's.
            Self::Transport(TransportError::Http {
                status: 300..=407 | 409..=428 | 430..=499,
                api_code: None,
            }) => FailureKind::NotOwnCord,
            Self::Transport(error) | Self::Refused { error, .. } => transport_kind(error),
            Self::Unconfirmed(_) => FailureKind::Unconfirmed,
            Self::Username(_) => FailureKind::InvalidInput,
            Self::Client(ClientError::BarrierPending) => FailureKind::SignOutPending,
            Self::Client(_) => FailureKind::Session,
        }
    }

    /// What the server said, when it refused a sign-in step with words. Kinds
    /// with a text of their own (a wrong password, a rate limit) have words
    /// too: show these for a refusal only the server can explain.
    pub fn said(&self) -> Option<&RefusalText> {
        match self {
            Self::Refused { said, .. } => Some(said),
            _ => None,
        }
    }

    /// The failure of a call that changes the account: a lost answer is not
    /// "no connection", as the server may have carried the call out.
    fn of_change(e: SignInError) -> Self {
        if e.error.may_have_been_carried_out() {
            Self::Unconfirmed(e.error)
        } else {
            e.into()
        }
    }
}

fn transport_kind(e: &TransportError) -> FailureKind {
    if let Some(why) = e.unreached() {
        return FailureKind::Unreachable(why);
    }
    match e {
        TransportError::Http { status, api_code } => http_kind(*status, *api_code),
        TransportError::Address(_) => FailureKind::Address,
        TransportError::PinRejected(_) => FailureKind::Certificate,
        TransportError::Redirect => FailureKind::NotOwnCord,
        // An OwnCord server answers in JSON, whatever its version.
        TransportError::Decode(e) if e.kind() == DecodeErrorKind::Syntax => FailureKind::NotOwnCord,
        TransportError::Decode(_) | TransportError::BodyTooLarge { .. } => FailureKind::Unreadable,
        _ => FailureKind::Server,
    }
}

fn http_kind(status: u16, code: Option<RestErrorCode>) -> FailureKind {
    match (status, code) {
        (_, Some(RestErrorCode::RecoveredSignInRequired)) => FailureKind::RecoveredSignInRequired,
        (400, Some(RestErrorCode::InvalidCredentials)) => FailureKind::RegistrationRejected,
        (400, _) => FailureKind::InvalidInput,
        // Only the server's own answer: a bare 401 comes from something in
        // front of it and says nothing about the password.
        (401, Some(RestErrorCode::Unauthorized)) => FailureKind::InvalidCredentials,
        (403, Some(RestErrorCode::RegistrationPaused)) => FailureKind::RegistrationPaused,
        (403, _) => FailureKind::Refused,
        (429, Some(RestErrorCode::AuthBusy)) => FailureKind::Busy,
        (429, _) => FailureKind::RateLimited,
        (500..=599, _) => FailureKind::Unavailable,
        _ => FailureKind::Server,
    }
}

impl From<TransportError> for FlowError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::PinRejected(p) => Self::Certificate(p),
            other => Self::Transport(other),
        }
    }
}

impl From<SignInError> for FlowError {
    fn from(e: SignInError) -> Self {
        let said = RefusalText::from(*e.refusal);
        match e.error {
            error @ TransportError::Http { .. } if said != RefusalText::default() => {
                Self::Refused {
                    error,
                    said: Box::new(said),
                }
            }
            error => error.into(),
        }
    }
}

/// A failed step that can be tried again: the state to retry with and why
/// it failed. Boxed in results, since the state holds the secrets.
#[derive(Debug)]
pub struct Retry<T> {
    /// The state to try again with.
    pub state: T,
    /// Why the step failed.
    pub error: FlowError,
}

/// How long the server has to end the sign-in of a removed account.
const FORGET_LOGOUT: Duration = Duration::from_secs(2);

/// A keyring that takes this long to fail is taken to hang, and is left
/// alone for [`SLOW_KEYRING_PAUSE`].
const SLOW_KEYRING: Duration = Duration::from_secs(5);
const SLOW_KEYRING_PAUSE: Duration = Duration::from_secs(30);

/// What a log out takes from the keychain; the identity key stays.
const SIGN_IN_ENTRIES: [AccountKind; 3] = [
    AccountKind::Token,
    AccountKind::Password,
    AccountKind::OutboxKey,
];

/// A parsed server address and the transport for it.
#[derive(Debug, Clone)]
pub struct Target {
    address: String,
    transport: Arc<Transport>,
}

impl Target {
    /// The server's key (TLS-3).
    pub fn key(&self) -> &ServerKey {
        self.transport.addr().key()
    }

    fn api(&self) -> Arc<dyn SignInApi> {
        Arc::clone(&self.transport) as _
    }

    /// The address to keep: as typed, without the rest of a pasted link.
    pub fn address(&self) -> &str {
        &self.address
    }
}

/// A session that `connect` accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    /// The new session.
    pub session: SessionId,
    /// The server's key (`host:port`), for the server tab.
    pub server: String,
    /// The signed-in user, when the server named it.
    pub user: Option<UserId>,
    /// The user's display name (or handle), when the server sent it.
    pub user_name: Option<String>,
    /// The token reached the keychain (and was read back).
    pub token_saved: bool,
    /// The OS keychain opened: without it nothing outlives this run.
    pub has_keychain: bool,
    /// The channel the last session of this account showed, from its warm
    /// start (D-194); already in the channel tree the session shows.
    pub last_channel: Option<ChannelId>,
    /// The drafts the last session of this account left.
    pub drafts: Vec<(ChannelId, SavedDraft)>,
    /// The server gave no answer yet: the session waits for it.
    pub waiting: bool,
}

/// Where the secrets of this computer are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretStore {
    /// In the OS keychain.
    Keychain,
    /// In sealed files, as the user chose (KEY-4).
    Files,
    /// Nowhere: there is no keychain, and the user did not choose files.
    Nowhere,
}

/// The flow's long-lived parts: the pin store the transports trust and the
/// keychain (absent when the OS offers none; then nothing is remembered).
#[derive(Clone)]
pub struct SignInFlow {
    pins: Arc<PinStore>,
    keychain: Arc<Mutex<Option<Keychain>>>,
    /// Whether the keychain above is over the sealed files.
    in_files: Arc<AtomicBool>,
    /// Whether a keychain that did not open is asked again at a sign-in.
    reopen: bool,
    /// When asking it again last took long and failed.
    reopen_failed: Arc<Mutex<Option<Instant>>>,
    /// Tokens of accounts that are not remembered: kept for this run only.
    session_tokens: Arc<Mutex<HashMap<(String, UserId), SecretString>>>,
    policy: AddrPolicy,
    options: TransportOptions,
    /// Where account folders live (warm start, D-194); `None` keeps
    /// nothing on disk.
    paths: Option<AppPaths>,
    /// The open warm-start files.
    warm_files: WarmFiles,
}

impl std::fmt::Debug for SignInFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInFlow")
            .field("keychain", &self.keychain().is_some())
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl SignInFlow {
    /// A flow over `pins` and an optional keychain.
    pub fn new(pins: Arc<PinStore>, keychain: Option<Keychain>, policy: AddrPolicy) -> Self {
        Self {
            pins,
            keychain: Arc::new(Mutex::new(keychain)),
            in_files: Arc::default(),
            reopen: false,
            reopen_failed: Arc::default(),
            session_tokens: Arc::default(),
            policy,
            options: TransportOptions::default(),
            paths: None,
            warm_files: WarmFiles::default(),
        }
    }

    /// A flow with an in-memory pin store (pins last for this run) and no
    /// keychain: nothing is remembered.
    pub fn in_memory() -> Self {
        Self::new(Arc::new(PinStore::new(None)), None, AddrPolicy::default())
    }

    /// A flow with an in-memory pin store (pins last for this run) over the
    /// OS keychain when one opens; without one nothing is remembered.
    pub async fn open_default() -> Self {
        Self::open_with_pins(Arc::new(PinStore::new(None)), None).await
    }

    /// A flow over `pins` (loaded from and saved to disk by the app) and the
    /// OS keychain when one opens, with its folders under `paths`. Without a
    /// keychain the sealed files stand in, once the user chose them; a
    /// keychain that opens again takes over what they hold.
    pub async fn open_with_pins(pins: Arc<PinStore>, paths: Option<AppPaths>) -> Self {
        let system = match Keychain::open_system().await {
            Ok(k) => Some(k),
            Err(e) => {
                tracing::warn!(error = %e, "no OS keychain");
                None
            }
        };
        let mut flow = Self::over(pins, paths, system).await;
        flow.reopen = true;
        flow
    }

    async fn over(pins: Arc<PinStore>, paths: Option<AppPaths>, system: Option<Keychain>) -> Self {
        let chosen = paths.as_ref().and_then(SealedFiles::chosen).map(Arc::new);
        let moved = match (&system, &chosen) {
            (Some(system), Some(files)) => Arc::clone(files).move_to(system).await,
            _ => false,
        };
        let files = chosen.filter(|_| !moved);
        let in_files = files.is_some();
        let keychain = files.map(|f| Keychain::new(f)).or(system);
        let mut flow = Self::new(pins, keychain, AddrPolicy::default());
        flow.in_files.store(in_files, atomic::Ordering::Relaxed);
        flow.paths = paths;
        flow
    }

    /// Where a remembered sign-in is kept now.
    pub async fn secret_store(&self) -> SecretStore {
        if self.opened_keychain().await.is_none() {
            SecretStore::Nowhere
        } else if self.in_files.load(atomic::Ordering::Relaxed) {
            SecretStore::Files
        } else {
            SecretStore::Keychain
        }
    }

    /// Keeps secrets in sealed files from now on, when there is no
    /// keychain: the user chose that. Returns where they are kept now.
    pub async fn keep_in_files(&self) -> SecretStore {
        if self.opened_keychain().await.is_none()
            && let Some(paths) = self.paths.clone()
        {
            match tokio::task::spawn_blocking(move || SealedFiles::choose(&paths)).await {
                Ok(Ok(files)) => {
                    let held = self.keychain.lock();
                    let mut held = held.unwrap_or_else(PoisonError::into_inner);
                    if held.is_none() {
                        *held = Some(Keychain::new(Arc::new(files)));
                        self.in_files.store(true, atomic::Ordering::Relaxed);
                    }
                }
                _ => tracing::warn!("the files for the sign-ins could not be made"),
            }
        }
        self.secret_store().await
    }

    fn keychain(&self) -> Option<Keychain> {
        let held = self.keychain.lock();
        held.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The keychain, asked for again when it did not open before (a keyring
    /// still locked at start).
    async fn opened_keychain(&self) -> Option<Keychain> {
        if let Some(open) = self.keychain() {
            return Some(open);
        }
        let failed = *self.reopen_failed();
        if !self.reopen || failed.is_some_and(|at| at.elapsed() < SLOW_KEYRING_PAUSE) {
            return None;
        }
        let started = Instant::now();
        match Keychain::open_system().await {
            Ok(k) => {
                // The user may have chosen files meanwhile: those stay.
                let held = self.keychain.lock();
                let mut held = held.unwrap_or_else(PoisonError::into_inner);
                Some(held.get_or_insert(k).clone())
            }
            Err(e) => {
                tracing::warn!(error = %e, "the OS keychain still does not open");
                // A keyring that hangs is not asked again at every step of
                // this sign-in.
                if started.elapsed() >= SLOW_KEYRING {
                    *self.reopen_failed() = Some(Instant::now());
                }
                None
            }
        }
    }

    fn reopen_failed(&self) -> MutexGuard<'_, Option<Instant>> {
        let held = self.reopen_failed.lock();
        held.unwrap_or_else(PoisonError::into_inner)
    }

    fn session_tokens(&self) -> MutexGuard<'_, HashMap<(String, UserId), SecretString>> {
        let held = self.session_tokens.lock();
        held.unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the sign-in token of `user` at the server `key`, from memory
    /// and the keychain. Returns whether it is gone.
    pub async fn forget_token(&self, key: &str, user: UserId) -> bool {
        self.session_tokens().remove(&(key.to_owned(), user));
        let Some(keychain) = self.keychain() else {
            return true;
        };
        match KeychainAccount::new(AccountKind::Token, user, key) {
            Ok(account) => keychain.delete(&account).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Takes the token of `user` out of the keychain and keeps it for this
    /// run only.
    pub async fn keep_for_run(&self, key: &str, user: UserId) {
        let Some(keychain) = self.keychain() else {
            return;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Token, user, key) else {
            return;
        };
        if let Ok(Some(token)) = keychain.get(&account).await {
            self.session_tokens().insert((key.to_owned(), user), token);
        }
        if let Err(e) = keychain.delete(&account).await {
            tracing::warn!(error = %e, "the token was not removed from the keychain");
        }
    }

    /// Puts the token of `user` that was to last this run only into the
    /// keychain. Returns whether it is there.
    pub async fn keep_session(&self, key: &str, user: UserId) -> bool {
        let id = (key.to_owned(), user);
        let held = self.session_tokens().get(&id).cloned();
        let (Some(token), Some(keychain)) = (held, self.opened_keychain().await) else {
            return false;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Token, user, key) else {
            return false;
        };
        if let Err(e) = keychain.set(&account, token).await {
            tracing::warn!(error = %e, "the session could not be kept");
            // A write that is only late must not stay behind.
            keychain.delete(&account).await.ok();
            return false;
        }
        self.session_tokens().remove(&id);
        true
    }

    /// Files the token of the sign-in of `user` that just connected: it is
    /// held for this run unless the keychain has it, which is what comes
    /// back. A sign-in held for this run that it replaces is ended.
    async fn file_token<F: Future<Output = ()>>(
        &self,
        key: &str,
        user: UserId,
        token: SecretString,
        token_saved: bool,
        kept_as_remembered: bool,
        logout: impl FnOnce(SecretString) -> F,
    ) -> bool {
        let id = (key.to_owned(), user);
        let held = self.session_tokens().remove(&id);
        // A token that was held was never in the keychain.
        let in_keychain = token_saved || (kept_as_remembered && held.is_none());
        let replaced = held.filter(|old| old.expose_secret() != token.expose_secret());
        if !in_keychain {
            self.forget_token(key, user).await;
            self.session_tokens().insert(id, token);
        }
        if let Some(old) = replaced {
            let _ = tokio::time::timeout(FORGET_LOGOUT, logout(old)).await;
        }
        in_keychain
    }

    /// Ends on their servers the sign-ins kept for this run only; called at
    /// quit. A remembered one is not among them. A server that does not
    /// answer is given up on.
    pub async fn end_run_sessions(&self) {
        self.end_run_sessions_with(|key, token| {
            let target = self.target(&key);
            async move {
                if let Ok(target) = target {
                    let _ = target.transport.logout(&token).await;
                }
            }
        })
        .await;
    }

    async fn end_run_sessions_with<F>(&self, logout: impl Fn(String, SecretString) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let held: Vec<_> = self.session_tokens().drain().collect();
        let mut ends = tokio::task::JoinSet::new();
        for ((key, _), token) in held {
            ends.spawn(tokio::time::timeout(FORGET_LOGOUT, logout(key, token)));
        }
        while ends.join_next().await.is_some() {}
    }

    /// Ends the session of a sign-in that is not going to connect, if the
    /// server answers in time.
    pub async fn end_session(&self, target: &Target, signed: SignedIn) {
        let logout = target.transport.logout(&signed.token);
        let _ = tokio::time::timeout(FORGET_LOGOUT, logout).await;
    }

    /// Removes what a log out takes for `user` at the server `key`: the
    /// account's folders, and its token (ended on the server), remembered
    /// password and outbox key. Returns whether it all went; without a
    /// keychain nothing can be said, so `false`.
    pub async fn remove_sign_in(&self, key: &str, user: UserId) -> bool {
        if self.opened_keychain().await.is_none() {
            return false;
        }
        let logout = |token| self.logout(key, token);
        self.remove_accounts(key, &[user], &SIGN_IN_ENTRIES, logout)
            .await
    }

    /// Removes the folders and keychain entries of `users` at the server
    /// `key`: token, remembered password, outbox key and identity key
    /// (KEY-6, forget). The sign-in of a token found there is then
    /// ended on the server, if it answers in time. Absent entries count as removed; without a keychain
    /// there is nothing to remove. Returns whether everything went.
    pub async fn forget_accounts(&self, key: &str, users: &[UserId]) -> bool {
        let logout = |token| self.logout(key, token);
        self.forget_accounts_with(key, users, logout).await
    }

    async fn logout(&self, key: &str, token: SecretString) {
        if let Ok(target) = self.target(key) {
            let _ = target.transport.logout(&token).await;
        }
    }

    async fn forget_accounts_with<F: Future<Output = ()>>(
        &self,
        key: &str,
        users: &[UserId],
        logout: impl Fn(SecretString) -> F,
    ) -> bool {
        let entries = [
            AccountKind::Token,
            AccountKind::Password,
            AccountKind::OutboxKey,
            AccountKind::Identity,
        ];
        self.remove_accounts(key, users, &entries, logout).await
    }

    async fn remove_accounts<F: Future<Output = ()>>(
        &self,
        key: &str,
        users: &[UserId],
        entries: &[AccountKind],
        logout: impl Fn(SecretString) -> F,
    ) -> bool {
        let mut all = self.remove_account_dirs(key, users).await;
        let mut tokens: Vec<SecretString> = {
            let mut held = self.session_tokens();
            users
                .iter()
                .filter_map(|&user| held.remove(&(key.to_owned(), user)))
                .collect()
        };
        let Some(keychain) = self.keychain() else {
            for token in tokens {
                let _ = tokio::time::timeout(FORGET_LOGOUT, logout(token)).await;
            }
            return all;
        };
        for &user in users {
            if let Ok(name) = KeychainAccount::new(AccountKind::Token, user, key)
                && let Ok(Some(token)) = keychain.get(&name).await
            {
                tokens.push(token);
            }
            for &kind in entries {
                all &= match KeychainAccount::new(kind, user, key) {
                    Ok(name) => keychain.delete(&name).await.is_ok(),
                    Err(_) => false,
                };
            }
        }
        for token in tokens {
            let _ = tokio::time::timeout(FORGET_LOGOUT, logout(token)).await;
        }
        all
    }

    /// Removes the folders of `users` at the server `key` (warm start,
    /// caches). Returns whether every one went.
    async fn remove_account_dirs(&self, key: &str, users: &[UserId]) -> bool {
        let Some(paths) = self.paths.clone() else {
            return true;
        };
        let (files, key, users) = (self.warm_files.clone(), key.to_owned(), users.to_vec());
        tokio::task::spawn_blocking(move || {
            // Closed first: a sign-in of the account still starting can
            // then not write its snapshot back.
            let dirs: Vec<PathBuf> = users
                .iter()
                .flat_map(|&user| files.close(&paths, &key, user))
                .collect();
            // Every folder is tried, even after one fails; emptied parents go too.
            owncord_persist::remove_account_dirs(&dirs)
        })
        .await
        .unwrap_or(false)
    }

    /// The password remembered for `user` at the server `key`, if the
    /// keychain holds one.
    pub async fn saved_password(&self, key: &str, user: UserId) -> SavedPassword {
        let Some(keychain) = self.opened_keychain().await else {
            return SavedPassword::Unreadable;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Password, user, key) else {
            return SavedPassword::Missing;
        };
        match keychain.get(&account).await {
            Ok(Some(found)) => SavedPassword::Found(found),
            Ok(None) => SavedPassword::Missing,
            Err(e) => {
                tracing::warn!(error = %e, "the remembered password could not be read");
                SavedPassword::Unreadable
            }
        }
    }

    /// The session kept for `user` at `target`, when the server still
    /// accepts it: signing in again needs no password and no code, and the
    /// server lists no new device. A token the server ended is removed;
    /// `None` then, and when none was kept. The keychain's token counts
    /// only for a `remembered` account; one found for another is removed.
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::password`], when the server did not say whether the
    /// session still runs. The token stays.
    pub async fn kept_session(
        &self,
        target: &Target,
        user: UserId,
        remembered: bool,
    ) -> Result<Option<SignedIn>, FlowError> {
        let key = target.key().as_str();
        let held = self.session_tokens().get(&(key.to_owned(), user)).cloned();
        if let Some(token) = held {
            return Ok(
                match check_kept_session(&*target.api(), token, user).await? {
                    KeptSession::Live(signed) => Some(signed),
                    KeptSession::Refused => None,
                    KeptSession::Ended => {
                        self.session_tokens().remove(&(key.to_owned(), user));
                        None
                    }
                },
            );
        }
        if !remembered {
            self.forget_token(key, user).await;
            return Ok(None);
        }
        let Some(keychain) = self.opened_keychain().await else {
            return Ok(None);
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Token, user, key) else {
            return Ok(None);
        };
        kept_session(&keychain, &account, &*target.api(), user).await
    }

    /// The session kept for the remembered `user` at `target` as it is, for
    /// a server that gives no answer now: the session asks it once it can.
    /// `None` when none was kept.
    pub async fn unasked_session(
        &self,
        target: &Target,
        user: UserId,
        username: String,
    ) -> Option<SignedIn> {
        let key = target.key().as_str();
        let held = self.session_tokens().get(&(key.to_owned(), user)).cloned();
        let token = match held {
            Some(token) => token,
            None => {
                let keychain = self.opened_keychain().await?;
                let account = KeychainAccount::new(AccountKind::Token, user, key).ok()?;
                keychain.get(&account).await.ok()??
            }
        };
        Some(SignedIn {
            token,
            user: Some(RestUser {
                id: user,
                username,
                display_name: None,
                avatar: None,
                totp_enabled: false,
            }),
            recovery_codes_remaining: None,
            kept: true,
            unasked: true,
        })
    }

    /// Remembers `password` for `user` at the server `key` (read back
    /// before it counts). Call only after `connect` returned `Ok` for that
    /// profile (section 3.5). Without a keychain nothing is saved.
    pub async fn save_password(&self, key: &str, user: UserId, password: SecretString) -> bool {
        let Some(keychain) = self.keychain() else {
            return false;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Password, user, key) else {
            return false;
        };
        match keychain.set(&account, password).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "the password could not be remembered");
                false
            }
        }
    }

    /// Forgets the password remembered for `user` at the server `key`.
    /// Absent counts as removed.
    pub async fn drop_password(&self, key: &str, user: UserId) -> bool {
        let Some(keychain) = self.keychain() else {
            return true;
        };
        match KeychainAccount::new(AccountKind::Password, user, key) {
            Ok(account) => keychain.delete(&account).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Asks the server at `address` how it is, timing the answer. No token
    /// is sent; an unpinned certificate is not offered for trust here. With
    /// what the server says about itself, when it answered that too.
    pub async fn health(&self, address: &str) -> (ServerHealth, Option<ServerInfo>) {
        let Ok(target) = self.target(address) else {
            return (ServerHealth::Unreachable, None);
        };
        let started = std::time::Instant::now();
        let health = match target
            .transport
            .get("/api/v1/health", None, Some(4096))
            .await
        {
            Ok(body) => match std::str::from_utf8(&body)
                .ok()
                .and_then(|text| decode_json::<HealthReply>("health", text).ok())
            {
                None => ServerHealth::Unreachable,
                Some(reply) if reply.status == "ok" => {
                    let latency = started.elapsed();
                    // Advisory: the refusal at the WebSocket is what counts.
                    let info = self.server_info(&target).await.ok();
                    let epoch = info.as_ref().and_then(|i| i.protocol_epoch);
                    let up = ServerHealth::Up {
                        online: reply.online_users,
                        latency,
                    };
                    return (needs_update(epoch).unwrap_or(up), info);
                }
                Some(_) => ServerHealth::Degraded,
            },
            Err(TransportError::Http { status: 503, .. }) => ServerHealth::Degraded,
            Err(TransportError::PinRejected(_)) => ServerHealth::Untrusted,
            Err(_) => ServerHealth::Unreachable,
        };
        (health, None)
    }

    /// Parses `address` and builds its transport.
    ///
    /// # Errors
    ///
    /// [`FlowError::Address`] or [`FlowError::Transport`].
    pub fn target(&self, address: &str) -> Result<Target, FlowError> {
        let address = typed_address(address, self.policy)?;
        let addr = ServerAddr::parse(&address, self.policy)?;
        let transport = Transport::new(addr, Arc::clone(&self.pins), self.options)?;
        Ok(Target {
            address,
            transport: Arc::new(transport),
        })
    }

    /// The password step.
    ///
    /// # Errors
    ///
    /// [`FlowError::Certificate`] when the certificate needs confirmation,
    /// otherwise the transport or server failure.
    pub async fn password(
        &self,
        target: &Target,
        username: String,
        password: SecretString,
    ) -> Result<SignInStep, FlowError> {
        Ok(sign_in(target.api(), username, password).await?)
    }

    /// Creates an account at `target`, once its username passes
    /// [`check_new_username`].
    ///
    /// # Errors
    ///
    /// [`FlowError::Username`] before anything is sent, otherwise as
    /// [`SignInFlow::password`], and [`FlowError::Unconfirmed`] when the
    /// answer was lost.
    pub async fn register(
        &self,
        target: &Target,
        mut registration: Registration,
    ) -> Result<RegisterStep, FlowError> {
        registration.username = check_new_username(&registration.username)?;
        register(target.api(), registration)
            .await
            .map_err(FlowError::of_change)
    }

    /// Recovers an account at `target` with a recovery kit secret or an
    /// owner-issued credential, giving it `new_password`.
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::register`].
    pub async fn recover(
        &self,
        target: &Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> Result<SignedIn, FlowError> {
        recover(target.api(), username, secret, new_password)
            .await
            .map_err(FlowError::of_change)
    }

    /// What `target` says about itself before sign-in, its name sanitised.
    /// No token is sent.
    ///
    /// # Errors
    ///
    /// [`FlowError::Certificate`] when the certificate is not trusted yet
    /// (nothing was asked), otherwise the transport failure.
    pub async fn server_info(&self, target: &Target) -> Result<ServerInfo, FlowError> {
        let mut info = target.transport.server_info().await?;
        info.name = sanitize_plain(info.name.trim(), PlainTextLimits::NAME).into_owned();
        Ok(info)
    }

    /// The icon of `target`. No token is sent.
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::server_info`].
    pub async fn server_icon(&self, target: &Target) -> Result<Vec<u8>, FlowError> {
        Ok(target.transport.server_icon().await?)
    }

    /// The TOTP step. A refused code keeps the challenge for another try.
    ///
    /// # Errors
    ///
    /// The challenge and the failure.
    pub async fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> Result<SignInStep, Box<Retry<TotpChallenge>>> {
        challenge.verify(code).await.map_err(|(state, e)| {
            Box::new(Retry {
                state,
                error: e.into(),
            })
        })
    }

    /// Pins the certificate the user confirmed.
    ///
    /// # Errors
    ///
    /// [`FlowError::Pin`], for example when the prompt is out of date.
    pub fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
        Ok(self.pins.confirm(pending)?)
    }

    /// Does the waiting that comes before [`Self::connect`]: for the keychain
    /// to open and for an earlier session of the account to end. `false`
    /// while that session is still signing out.
    pub async fn ready(
        &self,
        client: &ClientHandle,
        target: &Target,
        user: Option<UserId>,
    ) -> bool {
        self.opened_keychain().await;
        let profile = profile_key(target.key().as_str(), user);
        client.previous_ended(&profile).await
    }

    /// Starts the session, then keeps the token (in that order): in the
    /// keychain when the account is `remembered`, else for this run only,
    /// removing one saved before.
    ///
    /// # Errors
    ///
    /// The sign-in, returned for another try, and the failure
    /// ([`ClientError::BarrierPending`] while a sign-out of the profile
    /// runs).
    pub async fn connect(
        &self,
        client: &ClientHandle,
        target: &Target,
        signed: SignedIn,
        remembered: bool,
    ) -> Result<Connected, Box<Retry<SignedIn>>> {
        let keychain = self.opened_keychain().await;
        let user = signed.user.as_ref().map(|u| u.id);
        let user_name = signed.user.as_ref().map(|u| {
            u.display_name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| u.username.clone())
        });
        let key = target.key().as_str().to_owned();
        let profile = profile_key(&key, user);
        let mut params = ConnectParams::over_transport(
            profile,
            Arc::clone(&target.transport),
            signed.token.clone(),
        );
        // One that nobody asked about waits for its server instead.
        params.first_sign_in = !signed.unasked;
        let mut last_channel = None;
        let account = match (user, &keychain) {
            (Some(user), Some(keychain)) => {
                let warm = match self.paths.clone() {
                    Some(paths) => {
                        let (files, key) = (self.warm_files.clone(), key.clone());
                        tokio::task::spawn_blocking(move || files.open(&paths, &key, user))
                            .await
                            .ok()
                            .flatten()
                    }
                    None => None,
                };
                let (warm, dirs) = match warm {
                    Some((file, dirs)) => {
                        let reader = file.clone();
                        let seed = tokio::task::spawn_blocking(move || reader.load())
                            .await
                            .ok()
                            .flatten();
                        last_channel = seed.as_ref().and_then(|w| w.last_channel);
                        params.warm = Some(Warm {
                            seed,
                            sink: Arc::new(file.clone()),
                        });
                        (Some(file), dirs)
                    }
                    None => (None, Vec::new()),
                };
                params.account = Some(AccountData {
                    api: Arc::clone(&target.transport) as _,
                    keychain: keychain.clone(),
                    user,
                    host: key.clone(),
                    blobs: dirs
                        .get(1)
                        .map(|cache| cache.join(owncord_persist::BLOBS_DIR)),
                    dirs,
                    warm,
                });
                KeychainAccount::new(AccountKind::Token, user, &key).ok()
            }
            _ => None,
        };
        let (kept, waiting) = (signed.kept, signed.unasked);
        let account = account.filter(|_| !kept && remembered);
        let token = signed.token.clone();
        match connect_then_remember(client, keychain.as_ref(), params, account, token.clone()).await
        {
            Ok((session, token_saved)) => {
                let in_keychain = match user {
                    Some(user) => {
                        let logout = async |old| {
                            let _ = target.transport.logout(&old).await;
                        };
                        let kept_as_remembered = kept && remembered;
                        self.file_token(&key, user, token, token_saved, kept_as_remembered, logout)
                            .await
                    }
                    None => token_saved,
                };
                Ok(Connected {
                    session,
                    server: key,
                    user,
                    user_name,
                    token_saved: in_keychain,
                    has_keychain: keychain.is_some(),
                    last_channel,
                    drafts: client.drafts(session),
                    waiting,
                })
            }
            Err(e) => Err(Box::new(Retry {
                state: signed,
                error: e.into(),
            })),
        }
    }
}

/// The server key of the profile key `profile`.
pub(crate) fn server_of(profile: &str) -> &str {
    profile.rsplit_once('#').map_or(profile, |(key, _)| key)
}

/// The profile key: one live session per (server, account) (section 4.9).
pub fn profile_key(server: &str, user: Option<UserId>) -> String {
    match user {
        Some(u) => format!("{server}#{}", u.get()),
        None => server.to_owned(),
    }
}

/// [`SignInFlow::kept_session`] over the entry `account` of `keychain`.
async fn kept_session(
    keychain: &Keychain,
    account: &KeychainAccount,
    api: &dyn SignInApi,
    user: UserId,
) -> Result<Option<SignedIn>, FlowError> {
    let token = match keychain.get(account).await {
        Ok(Some(token)) => token,
        Ok(None) => return Ok(None),
        Err(e) => {
            tracing::warn!(error = %e, "the kept session could not be read");
            return Ok(None);
        }
    };
    match check_kept_session(api, token.clone(), user).await? {
        KeptSession::Live(signed) => Ok(Some(signed)),
        KeptSession::Refused => Ok(None),
        KeptSession::Ended => {
            // Another window may have signed in and saved its token by now.
            let now = keychain.get(account).await;
            let same = |t: &SecretString| t.expose_secret() == token.expose_secret();
            if !matches!(now, Ok(Some(t)) if same(&t)) {
                return Ok(None);
            }
            if let Err(e) = keychain.delete(account).await {
                tracing::warn!(error = %e, "an ended session's token was not removed");
            }
            Ok(None)
        }
    }
}

/// `connect`, then (only on `Ok`) the keychain write of `token` under
/// `account`. Returns the session and whether the token was saved.
///
/// # Errors
///
/// The [`ClientError`] of `connect`; nothing is written then.
pub async fn connect_then_remember(
    client: &ClientHandle,
    keychain: Option<&Keychain>,
    params: ConnectParams,
    account: Option<KeychainAccount>,
    token: SecretString,
) -> Result<(SessionId, bool), ClientError> {
    let session = client.connect(params).await?;
    let saved = match (keychain, account) {
        (Some(k), Some(a)) => match k.set(&a, token).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "the token could not be saved to the keychain");
                false
            }
        },
        _ => false,
    };
    Ok((session, saved))
}

/// Which side is too old, from the epoch the server says it speaks. Servers
/// that do not say it pass.
fn needs_update(server: Option<u32>) -> Option<ServerHealth> {
    match server?.cmp(&PROTOCOL_EPOCH) {
        Ordering::Greater => Some(ServerHealth::NeedsAppUpdate),
        Ordering::Less => Some(ServerHealth::NeedsServerUpdate),
        Ordering::Equal => None,
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use owncord_platform::KeyringBackend;
    use owncord_proto::DecodeError;

    use super::*;
    use crate::test_support::{FAKE_TOKEN, FAKE_USER, FakeSignIn, SUSPENDED_TOKEN};

    #[test]
    fn a_saved_server_says_which_side_is_too_old() {
        assert_eq!(needs_update(None), None);
        assert_eq!(needs_update(Some(PROTOCOL_EPOCH)), None);
        let older = needs_update(Some(PROTOCOL_EPOCH - 1));
        assert_eq!(older, Some(ServerHealth::NeedsServerUpdate));
        let newer = needs_update(Some(PROTOCOL_EPOCH + 1));
        assert_eq!(newer, Some(ServerHealth::NeedsAppUpdate));
    }

    /// The kept token starts a session for a server that gives no answer, and only
    /// the one of that account.
    #[tokio::test]
    async fn an_unasked_session_has_the_kept_token() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let (pins, policy) = (Arc::new(PinStore::new(None)), AddrPolicy::default());
        let flow = SignInFlow::new(pins, Some(keychain.clone()), policy);
        let target = flow.target("s.example").unwrap();
        let (a, b) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let entry = KeychainAccount::new(AccountKind::Token, a, target.key().as_str()).unwrap();
        keychain.set(&entry, "token".into()).await.unwrap();
        let signed = flow.unasked_session(&target, a, "alice".into()).await;
        let signed = signed.unwrap();
        assert_eq!(signed.token.expose_secret(), "token");
        assert!(signed.kept && signed.unasked);
        assert_eq!(signed.user.unwrap().id, a);
        let other = flow.unasked_session(&target, b, "bob".into()).await;
        assert!(other.is_none());
    }

    #[tokio::test]
    async fn a_remembered_password_reads_back_until_dropped() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = SignInFlow::new(
            Arc::new(PinStore::new(None)),
            Some(keychain),
            AddrPolicy::default(),
        );
        let (a, b) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let missing = |r: SavedPassword| matches!(r, SavedPassword::Missing);
        assert!(missing(flow.saved_password("s:443", a).await));
        assert!(flow.save_password("s:443", a, "pw".into()).await);
        let SavedPassword::Found(back) = flow.saved_password("s:443", a).await else {
            panic!("the password reads back");
        };
        assert_eq!(back.expose_secret(), "pw");
        assert!(
            missing(flow.saved_password("s:443", b).await),
            "per account"
        );
        assert!(missing(flow.saved_password("t:443", a).await), "per server");
        assert!(flow.drop_password("s:443", a).await);
        assert!(missing(flow.saved_password("s:443", a).await));
        assert!(
            flow.drop_password("s:443", a).await,
            "absent counts as removed"
        );
        let none = SignInFlow::in_memory();
        assert!(!none.save_password("s:443", a, "pw".into()).await);
        assert!(
            matches!(
                none.saved_password("s:443", a).await,
                SavedPassword::Unreadable
            ),
            "no keychain is not the same as no entry"
        );
    }

    /// A kept token signs in while the server accepts it. One the server
    /// ended, or another account's, is removed; that of an account that may
    /// not sign in now stays, and the sign-in says why.
    /// Edge case: an earlier build left a token for an account that is not
    /// remembered. It is removed, not used.
    #[tokio::test]
    async fn a_token_of_an_account_not_remembered_is_removed_unused() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = SignInFlow::new(
            Arc::new(PinStore::new(None)),
            Some(keychain.clone()),
            AddrPolicy::default(),
        );
        let user = FAKE_USER;
        let target = flow.target("chat.example").unwrap();
        let account =
            KeychainAccount::new(AccountKind::Token, user, target.key().as_str()).unwrap();
        keychain.set(&account, FAKE_TOKEN.into()).await.unwrap();
        let found = flow.kept_session(&target, user, false).await;
        assert!(matches!(found, Ok(None)), "{found:?}");
        assert!(keychain.get(&account).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_kept_session_lasts_until_the_server_ends_it() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let other = UserId::new(8).unwrap();
        let check = async |user: UserId, token: Option<&str>| {
            let account = KeychainAccount::new(AccountKind::Token, user, "s:443").unwrap();
            if let Some(token) = token {
                keychain.set(&account, token.into()).await.unwrap();
            }
            let found = kept_session(&keychain, &account, &FakeSignIn::default(), user).await;
            (found, keychain.get(&account).await.unwrap().is_some())
        };
        let (found, stays) = check(FAKE_USER, None).await;
        assert!(matches!(found, Ok(None)) && !stays, "{found:?}");
        let (found, stays) = check(FAKE_USER, Some(FAKE_TOKEN)).await;
        let signed = found.unwrap().unwrap();
        assert_eq!(signed.token.expose_secret(), FAKE_TOKEN);
        assert_eq!(signed.user.unwrap().id, FAKE_USER);
        assert!(signed.kept && stays);
        let (found, stays) = check(FAKE_USER, Some(SUSPENDED_TOKEN)).await;
        assert!(matches!(found, Ok(None)) && stays, "{found:?}");
        let (found, stays) = check(FAKE_USER, Some("ended")).await;
        assert!(matches!(found, Ok(None)) && !stays, "{found:?}");
        let (found, stays) = check(other, Some(FAKE_TOKEN)).await;
        assert!(matches!(found, Ok(None)) && !stays, "{found:?}");
    }

    /// Signing in again as an account whose sign-in is held for this run
    /// ends the one it replaces; coming back with the held one ends nothing.
    #[tokio::test]
    async fn a_replaced_sign_in_is_ended() {
        let flow = SignInFlow::in_memory();
        let user = UserId::new(1).unwrap();
        let ended = Mutex::new(Vec::new());
        let file = async |token: &str, saved: bool, kept: bool| {
            let logout = async |old: SecretString| {
                ended.lock().unwrap().push(old.expose_secret().to_owned());
            };
            flow.file_token("s:443", user, token.into(), saved, kept, logout)
                .await
        };
        assert!(!file("first", false, false).await);
        assert!(!file("second", false, false).await);
        assert!(!file("second", false, true).await, "held, not saved");
        assert!(file("third", true, false).await);
        assert_eq!(*ended.lock().unwrap(), ["first", "second"]);
        assert!(flow.session_tokens().is_empty());
    }

    /// Quitting ends the sign-ins that were not to be remembered, once
    /// each, and leaves a remembered one. A server that does not answer
    /// holds it up no longer than a log out.
    #[tokio::test(start_paused = true)]
    async fn quitting_ends_only_the_sign_ins_of_this_run() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = SignInFlow::new(
            Arc::new(PinStore::new(None)),
            Some(keychain.clone()),
            AddrPolicy::default(),
        );
        let (kept, once) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let entry = |u| KeychainAccount::new(AccountKind::Token, u, "s:443").unwrap();
        for (u, token) in [(kept, "token-kept"), (once, "token-once")] {
            keychain.set(&entry(u), token.into()).await.unwrap();
        }
        flow.keep_for_run("s:443", once).await;
        let ended = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..2 {
            let ended = Arc::clone(&ended);
            flow.end_run_sessions_with(move |key, token| {
                let token = token.expose_secret().to_owned();
                ended.lock().unwrap().push((key, token));
                std::future::pending::<()>()
            })
            .await;
        }
        let once = ("s:443".to_owned(), "token-once".to_owned());
        assert_eq!(*ended.lock().unwrap(), [once]);
        assert!(keychain.get(&entry(kept)).await.unwrap().is_some());
    }

    /// The sign-in of this run is kept after all: quitting leaves it, and
    /// the next start finds it. No password is written with it.
    #[tokio::test]
    async fn a_session_of_this_run_can_be_kept() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = || {
            let pins = Arc::new(PinStore::new(None));
            SignInFlow::new(pins, Some(keychain.clone()), AddrPolicy::default())
        };
        let (run, user) = (flow(), UserId::new(1).unwrap());
        let target = run.target("s").unwrap();
        let key = target.key().as_str();
        let token = KeychainAccount::new(AccountKind::Token, user, key).unwrap();
        assert!(!run.keep_session(key, user).await, "nothing to keep");
        run.file_token(key, user, "token".into(), false, false, async |_| ())
            .await;
        assert!(keychain.get(&token).await.unwrap().is_none());
        assert!(run.keep_session(key, user).await);
        run.end_run_sessions_with(|_, _| async { panic!("the kept one goes on") })
            .await;
        let next = flow().unasked_session(&target, user, "alice".into()).await;
        assert_eq!(next.unwrap().token.expose_secret(), "token");
        let password = flow().saved_password(key, user).await;
        assert!(matches!(password, SavedPassword::Missing));
    }

    /// A server removed after a restart: its stored sign-ins end there too,
    /// and leave the keychain also when the server does not answer.
    #[tokio::test(start_paused = true)]
    async fn forgetting_a_server_ends_its_stored_sign_ins() {
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = SignInFlow::new(
            Arc::new(PinStore::new(None)),
            Some(keychain.clone()),
            AddrPolicy::default(),
        );
        let (a, b) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let entry = |u| KeychainAccount::new(AccountKind::Token, u, "s:443").unwrap();
        for (u, token) in [(a, "token-a"), (b, "token-b")] {
            keychain.set(&entry(u), token.into()).await.unwrap();
        }
        let ended = std::sync::Mutex::new(Vec::new());
        let all = flow
            .forget_accounts_with("s:443", &[a, b], |token| {
                ended.lock().unwrap().push(token.expose_secret().to_owned());
                std::future::pending::<()>()
            })
            .await;
        assert!(all);
        assert_eq!(*ended.lock().unwrap(), ["token-a", "token-b"]);
        for u in [a, b] {
            assert!(keychain.get(&entry(u)).await.unwrap().is_none());
        }
    }

    /// Edge case: a server removed from the list with no live session (the
    /// app was restarted since): its accounts' folders still go.
    #[tokio::test]
    async fn forgetting_a_server_removes_its_account_folders() {
        let root = std::env::temp_dir().join(format!("oc-forget-{}", std::process::id()));
        let paths = AppPaths::from_root(&root);
        let pins = Arc::new(PinStore::new(None));
        let flow = SignInFlow::over(pins, Some(paths.clone()), None).await;
        let (a, b) = (UserId::new(1).unwrap(), UserId::new(2).unwrap());
        let hash = owncord_crypto::sha256_hex(b"s:443");
        let other = owncord_crypto::sha256_hex(b"t:443");
        for (h, u) in [(&hash, a), (&hash, b), (&other, a)] {
            for d in paths.account_dirs(h, u.get()).unwrap() {
                std::fs::create_dir_all(d.join("blobs")).unwrap();
                std::fs::write(d.join("blobs").join("f-1"), b"x").unwrap();
            }
        }
        assert!(flow.forget_accounts("s:443", &[a, b]).await);
        for d in [a, b]
            .iter()
            .flat_map(|u| paths.account_dirs(&hash, u.get()).unwrap())
        {
            assert!(!d.exists());
            assert!(
                !d.parent().unwrap().exists(),
                "the empty server folder goes too"
            );
        }
        for d in paths.account_dirs(&other, a.get()).unwrap() {
            assert!(
                d.join("blobs").join("f-1").exists(),
                "another server is kept"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Without a keychain nothing is kept until the user chooses files; the
    /// choice holds after a restart, and ends when a keychain opens.
    #[tokio::test]
    async fn files_stand_in_for_a_missing_keychain_once_chosen() {
        let root = std::env::temp_dir().join(format!("oc-no-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AppPaths::from_root(&root);
        let start = |system| {
            let pins = Arc::new(PinStore::new(None));
            SignInFlow::over(pins, Some(paths.clone()), system)
        };
        let user = UserId::new(7).unwrap();
        let password = || SecretString::from("pw");

        let flow = start(None).await;
        assert_eq!(flow.secret_store().await, SecretStore::Nowhere);
        assert!(!flow.save_password("s:443", user, password()).await);
        assert_eq!(flow.keep_in_files().await, SecretStore::Files);
        assert!(flow.save_password("s:443", user, password()).await);

        let again = start(None).await;
        assert_eq!(again.secret_store().await, SecretStore::Files);
        let found = |p| matches!(p, SavedPassword::Found(p) if p.expose_secret() == "pw");
        assert!(found(again.saved_password("s:443", user).await));

        let system = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let moved = start(Some(system)).await;
        assert_eq!(moved.keep_in_files().await, SecretStore::Keychain);
        assert!(found(moved.saved_password("s:443", user).await));
        assert!(!paths.sign_ins_dir().exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failures_map_to_what_the_screen_says() {
        let http = |status| {
            FlowError::from(TransportError::Http {
                status,
                api_code: None,
            })
        };
        // A bare 401 is not the server's word about the password.
        assert_eq!(http(401).kind(), FailureKind::NotOwnCord);
        assert_eq!(http(404).kind(), FailureKind::NotOwnCord);
        assert_eq!(http(429).kind(), FailureKind::RateLimited);
        assert_eq!(http(500).kind(), FailureKind::Unavailable);
        // A proxy whose server is not there.
        assert_eq!(http(502).kind(), FailureKind::Unreachable(Unreached::Down));
        let read = |kind| {
            FlowError::from(TransportError::Decode(DecodeError::new("reply", kind, ""))).kind()
        };
        assert_eq!(read(DecodeErrorKind::Syntax), FailureKind::NotOwnCord);
        assert_eq!(read(DecodeErrorKind::Shape), FailureKind::Unreadable);
        assert_eq!(
            FlowError::from(TransportError::Redirect).kind(),
            FailureKind::NotOwnCord
        );
        // A refusal with words is a server's, also with a code of a newer one.
        assert_eq!(refused(409, "no", None).kind(), FailureKind::Server);
        let coded = |status, code| http_kind(status, Some(code));
        use RestErrorCode as C;
        for (status, code, kind) in [
            (
                400,
                C::InvalidCredentials,
                FailureKind::RegistrationRejected,
            ),
            (400, C::InvalidInput, FailureKind::InvalidInput),
            (401, C::Unauthorized, FailureKind::InvalidCredentials),
            (403, C::RegistrationPaused, FailureKind::RegistrationPaused),
            (403, C::Forbidden, FailureKind::Refused),
            (429, C::AuthBusy, FailureKind::Busy),
            (429, C::RateLimited, FailureKind::RateLimited),
            (
                500,
                C::RecoveredSignInRequired,
                FailureKind::RecoveredSignInRequired,
            ),
            (500, C::InternalError, FailureKind::Unavailable),
        ] {
            assert_eq!(coded(status, code), kind, "{status} {code:?}");
        }
        assert_eq!(
            FlowError::from(TransportError::Connect).kind(),
            FailureKind::Unreachable(Unreached::Down)
        );
        assert_eq!(
            FlowError::from(ClientError::BarrierPending).kind(),
            FailureKind::SignOutPending
        );
        assert_eq!(
            FlowError::from(ClientError::ProfileLive).kind(),
            FailureKind::Session
        );
    }

    fn refused(status: u16, message: &str, appeal: Option<&str>) -> FlowError {
        FlowError::from(SignInError {
            error: TransportError::Http {
                status,
                api_code: None,
            },
            refusal: Box::new(Refusal {
                message: message.to_owned(),
                appeal_contact: appeal.map(str::to_owned),
                retry_after: None,
            }),
        })
    }

    #[test]
    fn a_refusal_shows_the_servers_words_on_one_clean_line() {
        let e = refused(
            403,
            " your account\nhas been \u{202E}suspended ",
            Some("mail mods@example.org"),
        );
        assert_eq!(e.kind(), FailureKind::Refused);
        let said = e.said().unwrap();
        assert_eq!(
            said.message.as_deref(),
            Some("your account has been suspended")
        );
        assert_eq!(
            said.appeal_contact.as_deref(),
            Some("mail mods@example.org")
        );
        assert!(!format!("{e:?} {e}").contains("suspended"), "LOG-3");

        let long = refused(400, &"x".repeat(5000), Some(" \u{200B}"));
        let said = long.said().unwrap();
        assert_eq!(
            said.message.as_ref().unwrap().chars().count(),
            MAX_REFUSAL_CHARS
        );
        assert_eq!(said.appeal_contact, None, "blank text is no text");
        assert!(refused(403, "", None).said().is_none());
    }

    /// Edge case: the connection drops after a registration or recovery was
    /// sent. That is not "no connection": the account may exist, or the
    /// recovery secret may be spent.
    #[test]
    fn a_lost_answer_to_a_change_is_unconfirmed() {
        let lost = |e: TransportError| FlowError::of_change(e.into()).kind();
        assert_eq!(
            lost(TransportError::Timeout(owncord_transport::Phase::Request)),
            FailureKind::Unconfirmed
        );
        assert_eq!(
            lost(TransportError::Io(std::io::ErrorKind::ConnectionReset)),
            FailureKind::Unconfirmed
        );
        assert_eq!(
            lost(TransportError::Connect),
            FailureKind::Unreachable(Unreached::Down)
        );
        assert_eq!(
            lost(TransportError::Http {
                status: 401,
                api_code: Some(RestErrorCode::Unauthorized)
            }),
            FailureKind::InvalidCredentials
        );
    }

    /// A name that breaks a rule never reaches the server.
    #[tokio::test]
    #[expect(clippy::disallowed_methods, reason = "G-070")]
    async fn a_new_username_is_checked_before_anything_is_sent() {
        let flow = SignInFlow::in_memory();
        let target = flow.target("127.0.0.1:1").unwrap();
        let registration = Registration {
            username: "everyone".to_owned(),
            password: SecretString::from("password"),
            invite: None,
        };
        let e = flow.register(&target, registration).await.unwrap_err();
        assert!(matches!(e, FlowError::Username(UsernameError::Reserved)));
        assert_eq!(e.kind(), FailureKind::InvalidInput);
    }

    #[test]
    fn profile_keys_name_the_account() {
        let u = UserId::new(7).unwrap();
        assert_eq!(profile_key("a.example:443", Some(u)), "a.example:443#7");
        assert_eq!(profile_key("a.example:443", None), "a.example:443");
    }
}
