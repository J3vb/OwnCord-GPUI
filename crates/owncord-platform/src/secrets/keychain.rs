//! OS keychain adapter (KEY-1, KEY-2, KEY-8; decision D-16).
//!
//! Every secret this client keeps lives in the OS keychain under the service
//! [`SERVICE`]. One real store crate is compiled in per target (Secret
//! Service on Linux, Credential Manager on Windows, the app's own keychain on
//! iOS); a target without one does not compile. Calls run on the blocking pool with a timeout
//! ([`KEYCHAIN_TIMEOUT`]) and at most [`MAX_CONCURRENT_CALLS`] in flight, and
//! every write is read back before it counts as done.

use std::collections::HashMap;
use std::fmt;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use keyring_core::{CredentialStore, Entry};
use owncord_proto::UserId;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
use ios as os;

/// Keychain service name for every entry of this client (KEY-1). Never the
/// current client's service (KEY-2).
pub const SERVICE: &str = "com.owncord.native";

/// Deadline for one keychain call, including the wait for a free slot
/// (KEY-8, NET-7).
pub const KEYCHAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Keychain calls allowed on the blocking pool at once. A call that timed out
/// keeps its slot until the OS call really returns, so a hung keychain can
/// hold at most this many blocking threads.
pub const MAX_CONCURRENT_CALLS: usize = 2;

/// Largest secret accepted for storage, in bytes. Tokens, passwords and
/// base64 keys are far smaller.
pub const MAX_SECRET_BYTES: usize = 16 * 1024;

/// Longest host part accepted in an account name, in bytes (a DNS name of
/// 253 bytes plus `:` and a five-digit port, with room to spare).
const MAX_HOST_BYTES: usize = 300;

/// One async lock per account name; idle entries are pruned on insert.
type AccountLocks = Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>;

/// Failure of a keychain call. Never carries secret material.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlatformError {
    /// No usable keychain backend; the reason is a fixed description.
    #[error("keychain unavailable: {0}")]
    Unavailable(&'static str),
    /// The keychain is locked or refused access.
    #[error("keychain access denied")]
    Denied,
    /// The call did not finish within its deadline.
    #[error("keychain call timed out")]
    Timeout,
    /// The OS keychain reported a failure.
    #[error("keychain backend failure")]
    Backend,
    /// The stored entry is unreadable (not UTF-8, wrong format, ambiguous).
    #[error("keychain entry is unreadable")]
    BadData,
    /// The account name or secret was refused (too long or malformed).
    #[error("keychain input refused")]
    InvalidInput,
    /// A write succeeded but reading it back gave a different value (KEY-1).
    #[error("keychain write did not read back")]
    ReadBackMismatch,
}

impl PlatformError {
    /// Maps a `keyring-core` error without formatting it: some variants carry
    /// the stored bytes, which may be a secret.
    fn from_keyring(err: &keyring_core::Error) -> Self {
        use keyring_core::Error as E;
        match err {
            E::NoStorageAccess(_) => Self::Denied,
            E::NoDefaultStore => Self::Unavailable("no keychain store"),
            E::NotSupportedByStore(_) => Self::Unavailable("operation not supported by store"),
            E::BadEncoding(_) | E::BadDataFormat(..) | E::BadStoreFormat(_) | E::Ambiguous(_) => {
                Self::BadData
            }
            E::TooLong(..) | E::Invalid(..) => Self::InvalidInput,
            _ => Self::Backend,
        }
    }
}

/// Which secret an account name holds (KEY-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountKind {
    /// Session token.
    Token,
    /// Remembered password.
    Password,
    /// Identity private key.
    Identity,
    /// Outbox sealing key (section 11.3).
    OutboxKey,
}

impl AccountKind {
    /// The account-name prefix.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Password => "password",
            Self::Identity => "identity",
            Self::OutboxKey => "outboxkey",
        }
    }
}

/// A validated keychain account name, `{kind}:{userId}@{host}` (KEY-2).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct KeychainAccount(String);

impl KeychainAccount {
    /// Builds the account name for `kind`, `user` and the server key `host`
    /// (the pin-store key: punycode host, optional `:port`).
    ///
    /// # Errors
    ///
    /// [`PlatformError::InvalidInput`] when `host` is empty, longer than 300
    /// bytes, or contains whitespace, control characters, `@` or `/`.
    pub fn new(kind: AccountKind, user: UserId, host: &str) -> Result<Self, PlatformError> {
        let bad = host.is_empty()
            || host.len() > MAX_HOST_BYTES
            || host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '@' || c == '/');
        if bad {
            return Err(PlatformError::InvalidInput);
        }
        Ok(Self(format!("{}:{}@{}", kind.prefix(), user.get(), host)))
    }

    /// Reads a name [`KeychainAccount::as_str`] gave.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let (kind, rest) = name.split_once(':')?;
        let (user, host) = rest.split_once('@')?;
        let kinds = [
            AccountKind::Token,
            AccountKind::Password,
            AccountKind::Identity,
            AccountKind::OutboxKey,
        ];
        let kind = kinds.into_iter().find(|k| k.prefix() == kind)?;
        let user = UserId::new(user.parse().ok()?)?;
        Self::new(kind, user, host).ok().filter(|a| a.0 == name)
    }

    /// The account name as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for KeychainAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("KeychainAccount").field(&self.0).finish()
    }
}

/// A synchronous keychain backend. Calls may block; [`Keychain`] runs them
/// on the blocking pool.
pub trait SecretBackend: Send + Sync + 'static {
    /// Reads the secret for `account`; `Ok(None)` when there is no entry.
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`] the backend reports.
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError>;

    /// Stores `secret` for `account`, replacing any previous value.
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`] the backend reports.
    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError>;

    /// Removes the entry for `account`; a missing entry is success.
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`] the backend reports.
    fn delete(&self, account: &str) -> Result<(), PlatformError>;
}

/// [`SecretBackend`] over a `keyring-core` credential store.
pub struct KeyringBackend {
    store: Arc<CredentialStore>,
}

impl fmt::Debug for KeyringBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringBackend")
            .field("vendor", &self.store.vendor())
            .finish()
    }
}

impl KeyringBackend {
    /// Wraps an existing store (tests pass `keyring_core::mock::Store`).
    #[must_use]
    pub fn from_store(store: Arc<CredentialStore>) -> Self {
        Self { store }
    }

    /// An in-memory store with no persistence, for tests and for the "do not
    /// remember" mode (KEY-4).
    ///
    /// # Errors
    ///
    /// [`PlatformError::Unavailable`] if the store cannot be built.
    pub fn in_memory() -> Result<Self, PlatformError> {
        let store: Arc<CredentialStore> = keyring_core::mock::Store::new()
            .map_err(|_| PlatformError::Unavailable("in-memory store"))?;
        Ok(Self::from_store(store))
    }

    /// Opens the OS keychain for this target. May block (it connects to the
    /// session bus on Linux); prefer [`Keychain::open_system`].
    ///
    /// # Errors
    ///
    /// [`PlatformError::Unavailable`] when the OS keychain cannot be reached
    /// (no Secret Service on Linux, KEY-4).
    pub fn system() -> Result<Self, PlatformError> {
        os::open().map(Self::from_store)
    }

    fn entry(&self, account: &str) -> Result<Entry, PlatformError> {
        Entry::new_in_store(&self.store, SERVICE, account)
            .map_err(|e| PlatformError::from_keyring(&e))
    }
}

impl SecretBackend for KeyringBackend {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        match self.entry(account)?.get_password() {
            Ok(value) => Ok(Some(SecretString::from(value))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(PlatformError::from_keyring(&e)),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.entry(account)?
            .set_password(secret)
            .map_err(|e| PlatformError::from_keyring(&e))
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(PlatformError::from_keyring(&e)),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "ios", windows)))]
compile_error!("owncord-platform needs a real keychain backend for this target (KEY-1)");

/// Async keychain front end: blocking pool, timeout, concurrency cap and
/// read-back on write (KEY-1, KEY-8).
#[derive(Clone)]
pub struct Keychain {
    backend: Arc<dyn SecretBackend>,
    permits: Arc<Semaphore>,
    accounts: AccountLocks,
    timeout: Duration,
}

impl fmt::Debug for Keychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keychain")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Keychain {
    /// A keychain over `backend` with the default timeout.
    #[must_use]
    pub fn new(backend: Arc<dyn SecretBackend>) -> Self {
        Self {
            backend,
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS)),
            accounts: Arc::default(),
            timeout: KEYCHAIN_TIMEOUT,
        }
    }

    /// Replaces the per-call deadline (tests use a short one).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Opens the OS keychain on the blocking pool, within the timeout.
    ///
    /// # Errors
    ///
    /// [`PlatformError::Unavailable`] or [`PlatformError::Timeout`].
    pub async fn open_system() -> Result<Self, PlatformError> {
        let opened = tokio::time::timeout(
            KEYCHAIN_TIMEOUT,
            tokio::task::spawn_blocking(KeyringBackend::system),
        )
        .await
        .map_err(|_| PlatformError::Timeout)?
        .map_err(|_| PlatformError::Backend)??;
        Ok(Self::new(Arc::new(opened)))
    }

    /// Reads the secret for `account`; `Ok(None)` when absent.
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`]; [`PlatformError::Timeout`] past the deadline.
    pub async fn get(
        &self,
        account: &KeychainAccount,
    ) -> Result<Option<SecretString>, PlatformError> {
        let name = account.0.clone();
        self.run(&account.0, move |b| b.get(&name)).await
    }

    /// Stores `secret` for `account` and reads it back (KEY-1).
    ///
    /// # Errors
    ///
    /// [`PlatformError::InvalidInput`] for an empty or oversized secret,
    /// [`PlatformError::ReadBackMismatch`] when the read-back differs, or any
    /// backend error.
    pub async fn set(
        &self,
        account: &KeychainAccount,
        secret: SecretString,
    ) -> Result<(), PlatformError> {
        let len = secret.expose_secret().len();
        if len == 0 || len > MAX_SECRET_BYTES {
            return Err(PlatformError::InvalidInput);
        }
        let name = account.0.clone();
        self.run(&account.0, move |b| {
            b.set(&name, secret.expose_secret())?;
            match b.get(&name)? {
                Some(back) if back.expose_secret() == secret.expose_secret() => Ok(()),
                _ => Err(PlatformError::ReadBackMismatch),
            }
        })
        .await
    }

    /// Removes the entry for `account`; absent is success (KEY-6). Once asked
    /// for it runs, also when the caller waits no longer: behind the calls
    /// made before it for that account, before those made after it.
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`]; [`PlatformError::Timeout`] past the deadline,
    /// and the entry then goes once the keychain answers again.
    pub async fn delete(&self, account: &KeychainAccount) -> Result<(), PlatformError> {
        let name = account.0.clone();
        let work = self.work(&account.0, move |b| b.delete(&name));
        let mut work = Box::pin(tokio::task::unconstrained(work));
        // This poll takes the place in the queue: a write asked for next
        // cannot overtake the task.
        let first = poll_fn(|cx| Poll::Ready(work.as_mut().poll(cx))).await;
        if let Poll::Ready(done) = first {
            return done;
        }
        match tokio::time::timeout(self.timeout, tokio::spawn(work)).await {
            Ok(done) => done.map_err(|_| PlatformError::Backend)?,
            Err(_) => Err(PlatformError::Timeout),
        }
    }

    /// The lock for `account`, created on first use.
    fn account_lock(&self, account: &str) -> Arc<AsyncMutex<()>> {
        let mut map = self.accounts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lock) = map.get(account) {
            return Arc::clone(lock);
        }
        // Drop locks nobody holds or waits for, so the map stays small.
        map.retain(|_, lock| Arc::strong_count(lock) > 1);
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(account.to_owned(), Arc::clone(&lock));
        lock
    }

    /// [`Self::work`] within the timeout. A call still waiting for its turn
    /// then is dropped.
    async fn run<T, F>(&self, account: &str, call: F) -> Result<T, PlatformError>
    where
        T: Send + 'static,
        F: FnOnce(&dyn SecretBackend) -> Result<T, PlatformError> + Send + 'static,
    {
        tokio::time::timeout(self.timeout, self.work(account, call))
            .await
            .map_err(|_| PlatformError::Timeout)?
    }

    /// Runs `call` on the blocking pool. Calls for one account run one at a
    /// time and in order: the account lock and a pool slot are held until
    /// the OS call really returns, even after the caller timed out, so a
    /// later delete never runs before an earlier write has finished.
    fn work<T, F>(
        &self,
        account: &str,
        call: F,
    ) -> impl Future<Output = Result<T, PlatformError>> + Send + 'static + use<T, F>
    where
        T: Send + 'static,
        F: FnOnce(&dyn SecretBackend) -> Result<T, PlatformError> + Send + 'static,
    {
        let backend = Arc::clone(&self.backend);
        let permits = Arc::clone(&self.permits);
        let lock = self.account_lock(account);
        async move {
            let turn = lock.lock_owned().await;
            let permit = permits
                .acquire_owned()
                .await
                .map_err(|_| PlatformError::Unavailable("keychain closed"))?;
            tokio::task::spawn_blocking(move || {
                let _turn = turn;
                let _permit = permit;
                call(backend.as_ref())
            })
            .await
            .map_err(|_| PlatformError::Backend)?
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests;
