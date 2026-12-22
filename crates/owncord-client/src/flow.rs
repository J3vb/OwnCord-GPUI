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

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use owncord_core::Warm;
use owncord_persist::AppPaths;
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::decode_json;
use owncord_proto::payloads::HealthReply;
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_transport::{
    AddrError, AddrPolicy, PendingCert, PinError, PinStore, ServerAddr, ServerKey, Transport,
    TransportError, TransportOptions, typed_address,
};
use secrecy::SecretString;

use crate::client::{AccountData, ClientHandle, ConnectParams};
use crate::error::{ClientError, SignInError};
use crate::signin::{SignInStep, SignedIn, TotpChallenge, sign_in};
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
    /// Pinning the confirmed certificate failed.
    #[error(transparent)]
    Pin(#[from] PinError),
    /// The client refused the session.
    #[error(transparent)]
    Client(#[from] ClientError),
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
    /// No connection to the server.
    Unreachable,
    /// The server failed the request.
    Server,
    /// A sign-out of the same profile still runs; try again.
    SignOutPending,
    /// The session could not start.
    Session,
    /// The saved password is no longer in the keychain.
    SavedPasswordGone,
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
            Self::Transport(t) => transport_kind(t),
            Self::Client(ClientError::BarrierPending) => FailureKind::SignOutPending,
            Self::Client(_) => FailureKind::Session,
        }
    }
}

fn transport_kind(e: &TransportError) -> FailureKind {
    match e {
        TransportError::Http { status: 401, .. } => FailureKind::InvalidCredentials,
        TransportError::Http { status: 429, .. } => FailureKind::RateLimited,
        TransportError::Address(_) => FailureKind::Address,
        TransportError::PinRejected(_) => FailureKind::Certificate,
        TransportError::Dns
        | TransportError::Connect
        | TransportError::Timeout(_)
        | TransportError::Tls
        | TransportError::Proxy
        | TransportError::Io(_)
        | TransportError::Closed
        | TransportError::WebPage => FailureKind::Unreachable,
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
        match e {
            SignInError::Transport(t) => t.into(),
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
    /// The channel the last session of this account showed, from its warm
    /// start (D-194); already in the channel tree the session shows.
    pub last_channel: Option<ChannelId>,
    /// The drafts the last session of this account left.
    pub drafts: Vec<(ChannelId, SavedDraft)>,
}

/// The flow's long-lived parts: the pin store the transports trust and the
/// keychain (absent when the OS offers none; then nothing is remembered).
#[derive(Clone)]
pub struct SignInFlow {
    pins: Arc<PinStore>,
    keychain: Option<Keychain>,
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
            .field("keychain", &self.keychain.is_some())
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl SignInFlow {
    /// A flow over `pins` and an optional keychain.
    pub fn new(pins: Arc<PinStore>, keychain: Option<Keychain>, policy: AddrPolicy) -> Self {
        Self {
            pins,
            keychain,
            policy,
            options: TransportOptions::default(),
            paths: None,
            warm_files: WarmFiles::default(),
        }
    }

    /// Keeps each account's warm start under `paths` (D-194), and removes
    /// the account folders when an account is forgotten.
    #[must_use]
    pub fn with_paths(mut self, paths: AppPaths) -> Self {
        self.paths = Some(paths);
        self
    }

    /// A flow with an in-memory pin store (pins last for this run) and no
    /// keychain: nothing is remembered.
    pub fn in_memory() -> Self {
        Self::new(Arc::new(PinStore::new(None)), None, AddrPolicy::default())
    }

    /// A flow with an in-memory pin store (pins last for this run) over the
    /// OS keychain when one opens; without one nothing is remembered.
    pub async fn open_default() -> Self {
        Self::open_with_pins(Arc::new(PinStore::new(None))).await
    }

    /// A flow over `pins` (loaded from and saved to disk by the app) and the
    /// OS keychain when one opens.
    pub async fn open_with_pins(pins: Arc<PinStore>) -> Self {
        let keychain = match Keychain::open_system().await {
            Ok(k) => Some(k),
            Err(e) => {
                tracing::warn!(error = %e, "no OS keychain: sign-ins are not remembered");
                None
            }
        };
        Self::new(pins, keychain, AddrPolicy::default())
    }

    /// Removes the folders and keychain entries of `users` at the server
    /// `key`: token, remembered password, outbox key and identity key
    /// (KEY-6, forget). The sign-in of a token found there is then
    /// ended on the server, if it answers in time. Absent entries count as removed; without a keychain
    /// there is nothing to remove. Returns whether everything went.
    pub async fn forget_accounts(&self, key: &str, users: &[UserId]) -> bool {
        self.forget_accounts_with(key, users, |token| async move {
            if let Ok(target) = self.target(key) {
                let _ = target.transport.logout(&token).await;
            }
        })
        .await
    }

    async fn forget_accounts_with<F: Future<Output = ()>>(
        &self,
        key: &str,
        users: &[UserId],
        logout: impl Fn(SecretString) -> F,
    ) -> bool {
        let mut all = self.remove_account_dirs(key, users).await;
        let Some(keychain) = &self.keychain else {
            return all;
        };
        let mut tokens = Vec::new();
        for &user in users {
            if let Ok(name) = KeychainAccount::new(AccountKind::Token, user, key)
                && let Ok(Some(token)) = keychain.get(&name).await
            {
                tokens.push(token);
            }
            for kind in [
                AccountKind::Token,
                AccountKind::Password,
                AccountKind::OutboxKey,
                AccountKind::Identity,
            ] {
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
        let Some(keychain) = &self.keychain else {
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

    /// Remembers `password` for `user` at the server `key` (read back
    /// before it counts). Call only after `connect` returned `Ok` for that
    /// profile (section 3.5). Without a keychain nothing is saved.
    pub async fn save_password(&self, key: &str, user: UserId, password: SecretString) -> bool {
        let Some(keychain) = &self.keychain else {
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
        let Some(keychain) = &self.keychain else {
            return true;
        };
        match KeychainAccount::new(AccountKind::Password, user, key) {
            Ok(account) => keychain.delete(&account).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Asks the server at `address` how it is, timing the answer. No token
    /// is sent; an unpinned certificate is not offered for trust here.
    pub async fn health(&self, address: &str) -> ServerHealth {
        let Ok(target) = self.target(address) else {
            return ServerHealth::Unreachable;
        };
        let started = std::time::Instant::now();
        match target
            .transport
            .get("/api/v1/health", None, Some(4096))
            .await
        {
            Ok(body) => match std::str::from_utf8(&body)
                .ok()
                .and_then(|text| decode_json::<HealthReply>("health", text).ok())
            {
                None => ServerHealth::Unreachable,
                Some(reply) if reply.status == "ok" => ServerHealth::Up {
                    online: reply.online_users,
                    latency: started.elapsed(),
                },
                Some(_) => ServerHealth::Degraded,
            },
            Err(TransportError::Http { status: 503, .. }) => ServerHealth::Degraded,
            Err(TransportError::PinRejected(_)) => ServerHealth::Untrusted,
            Err(_) => ServerHealth::Unreachable,
        }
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
        let api = Arc::clone(&target.transport) as Arc<dyn crate::signin::SignInApi>;
        Ok(sign_in(api, username, password).await?)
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

    /// Starts the session, then saves the token (in that order).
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
    ) -> Result<Connected, Box<Retry<SignedIn>>> {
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
        params.first_sign_in = true;
        let mut last_channel = None;
        let account = match (user, &self.keychain) {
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
        let token = signed.token.clone();
        match connect_then_remember(client, self.keychain.as_ref(), params, account, token).await {
            Ok((session, token_saved)) => Ok(Connected {
                session,
                server: key,
                user,
                user_name,
                token_saved,
                last_channel,
                drafts: client.drafts(session),
            }),
            Err(e) => Err(Box::new(Retry {
                state: signed,
                error: e.into(),
            })),
        }
    }
}

/// The profile key: one live session per (server, account) (section 4.9).
pub fn profile_key(server: &str, user: Option<UserId>) -> String {
    match user {
        Some(u) => format!("{server}#{}", u.get()),
        None => server.to_owned(),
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

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use owncord_platform::KeyringBackend;
    use secrecy::ExposeSecret as _;

    use super::*;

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
        let flow = SignInFlow::in_memory().with_paths(paths.clone());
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

    #[test]
    fn failures_map_to_what_the_screen_says() {
        let http = |status| {
            FlowError::from(TransportError::Http {
                status,
                api_code: None,
            })
        };
        assert_eq!(http(401).kind(), FailureKind::InvalidCredentials);
        assert_eq!(http(429).kind(), FailureKind::RateLimited);
        assert_eq!(http(500).kind(), FailureKind::Server);
        assert_eq!(
            FlowError::from(TransportError::Connect).kind(),
            FailureKind::Unreachable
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

    #[test]
    fn profile_keys_name_the_account() {
        let u = UserId::new(7).unwrap();
        assert_eq!(profile_key("a.example:443", Some(u)), "a.example:443#7");
        assert_eq!(profile_key("a.example:443", None), "a.example:443");
    }
}
