//! OS keychain adapter (KEY-1, KEY-2, KEY-8; decision D-16).
//!
//! Every secret this client keeps lives in the OS keychain under the service
//! [`SERVICE`]. One real store crate is compiled in per target (Secret
//! Service on Linux, Credential Manager on Windows); a target without one does
//! not compile. Calls run on the blocking pool with a timeout
//! ([`KEYCHAIN_TIMEOUT`]) and at most [`MAX_CONCURRENT_CALLS`] in flight, and
//! every write is read back before it counts as done.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use keyring_core::{CredentialStore, Entry};
use owncord_proto::UserId;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::Semaphore;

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
        system::open().map(Self::from_store)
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

#[cfg(target_os = "linux")]
mod system {
    use super::{Arc, CredentialStore, PlatformError};

    pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
        let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new()
            .map_err(|_| PlatformError::Unavailable("no Secret Service on the session bus"))?;
        Ok(store)
    }
}

#[cfg(windows)]
mod system {
    use super::{Arc, CredentialStore, PlatformError};

    pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
        let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new()
            .map_err(|_| PlatformError::Unavailable("Credential Manager"))?;
        Ok(store)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("owncord-platform needs a real keychain backend for this target (KEY-1)");

/// Async keychain front end: blocking pool, timeout, concurrency cap and
/// read-back on write (KEY-1, KEY-8).
#[derive(Clone)]
pub struct Keychain {
    backend: Arc<dyn SecretBackend>,
    permits: Arc<Semaphore>,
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
        self.run(move |b| b.get(&name)).await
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
        self.run(move |b| {
            b.set(&name, secret.expose_secret())?;
            match b.get(&name)? {
                Some(back) if back.expose_secret() == secret.expose_secret() => Ok(()),
                _ => Err(PlatformError::ReadBackMismatch),
            }
        })
        .await
    }

    /// Removes the entry for `account`; absent is success (KEY-6).
    ///
    /// # Errors
    ///
    /// Any [`PlatformError`]; [`PlatformError::Timeout`] past the deadline.
    pub async fn delete(&self, account: &KeychainAccount) -> Result<(), PlatformError> {
        let name = account.0.clone();
        self.run(move |b| b.delete(&name)).await
    }

    async fn run<T, F>(&self, call: F) -> Result<T, PlatformError>
    where
        T: Send + 'static,
        F: FnOnce(&dyn SecretBackend) -> Result<T, PlatformError> + Send + 'static,
    {
        let backend = Arc::clone(&self.backend);
        let permits = Arc::clone(&self.permits);
        let work = async move {
            let permit = permits
                .acquire_owned()
                .await
                .map_err(|_| PlatformError::Unavailable("keychain closed"))?;
            tokio::task::spawn_blocking(move || {
                // The slot is held until the OS call returns, even after the
                // caller gave up, so a hung keychain cannot pile up threads.
                let _permit = permit;
                call(backend.as_ref())
            })
            .await
            .map_err(|_| PlatformError::Backend)?
        };
        tokio::time::timeout(self.timeout, work)
            .await
            .map_err(|_| PlatformError::Timeout)?
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

    use super::*;

    fn account(kind: AccountKind) -> KeychainAccount {
        let user = UserId::new(7).unwrap();
        KeychainAccount::new(kind, user, "chat.example.org:8443").unwrap()
    }

    fn mock_keychain() -> Keychain {
        Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()))
    }

    #[test]
    fn account_names_follow_key_2() {
        assert_eq!(
            account(AccountKind::Token).as_str(),
            "token:7@chat.example.org:8443"
        );
        assert_eq!(
            account(AccountKind::OutboxKey).as_str(),
            "outboxkey:7@chat.example.org:8443"
        );
        let user = UserId::new(1).unwrap();
        for host in ["", "a b", "a@b", "a/b", "a\u{7}b"] {
            assert_eq!(
                KeychainAccount::new(AccountKind::Password, user, host),
                Err(PlatformError::InvalidInput)
            );
        }
        let long = "a".repeat(MAX_HOST_BYTES + 1);
        assert!(KeychainAccount::new(AccountKind::Password, user, &long).is_err());
    }

    #[tokio::test]
    async fn set_reads_back_get_and_delete() {
        let kc = mock_keychain();
        let acct = account(AccountKind::Token);
        assert!(kc.get(&acct).await.unwrap().is_none());
        kc.set(&acct, SecretString::from("tok-1".to_owned()))
            .await
            .unwrap();
        assert_eq!(
            kc.get(&acct).await.unwrap().unwrap().expose_secret(),
            "tok-1"
        );
        kc.delete(&acct).await.unwrap();
        assert!(kc.get(&acct).await.unwrap().is_none());
        // Deleting an absent entry is success.
        kc.delete(&acct).await.unwrap();
    }

    #[tokio::test]
    async fn empty_and_oversized_secrets_are_refused() {
        let kc = mock_keychain();
        let acct = account(AccountKind::Password);
        let empty = kc.set(&acct, SecretString::from(String::new())).await;
        assert_eq!(empty, Err(PlatformError::InvalidInput));
        let big = SecretString::from("x".repeat(MAX_SECRET_BYTES + 1));
        assert_eq!(kc.set(&acct, big).await, Err(PlatformError::InvalidInput));
    }

    #[tokio::test]
    async fn locked_store_maps_to_denied() {
        let backend = KeyringBackend::in_memory().unwrap();
        let entry = backend.entry("token:7@h").unwrap();
        let cred: &keyring_core::mock::Cred = entry.as_any().downcast_ref().unwrap();
        cred.set_error(keyring_core::Error::NoStorageAccess("locked".into()));
        let kc = Keychain::new(Arc::new(backend));
        let acct = KeychainAccount::new(AccountKind::Token, UserId::new(7).unwrap(), "h").unwrap();
        assert_eq!(kc.get(&acct).await.unwrap_err(), PlatformError::Denied);
        // The mock clears the error after one call.
        assert!(kc.get(&acct).await.unwrap().is_none());
    }

    #[test]
    fn bad_encoding_never_formats_the_bytes() {
        let err = keyring_core::Error::BadEncoding(b"secret-bytes".to_vec());
        let mapped = PlatformError::from_keyring(&err);
        assert_eq!(mapped, PlatformError::BadData);
        assert!(!format!("{mapped} {mapped:?}").contains("secret"));
    }

    /// A backend whose `set` stores a different value than it was given.
    struct Lossy;
    impl SecretBackend for Lossy {
        fn get(&self, _: &str) -> Result<Option<SecretString>, PlatformError> {
            Ok(Some(SecretString::from("truncated".to_owned())))
        }
        fn set(&self, _: &str, _: &str) -> Result<(), PlatformError> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn write_that_does_not_read_back_is_an_error() {
        let kc = Keychain::new(Arc::new(Lossy));
        let result = kc
            .set(
                &account(AccountKind::Identity),
                SecretString::from("full".to_owned()),
            )
            .await;
        assert_eq!(result, Err(PlatformError::ReadBackMismatch));
    }

    /// A backend that blocks every call until the test releases it.
    struct Hung {
        release: Mutex<Receiver<()>>,
    }
    impl Hung {
        fn new() -> (Self, SyncSender<()>) {
            let (tx, rx) = sync_channel(0);
            (
                Self {
                    release: Mutex::new(rx),
                },
                tx,
            )
        }
        fn wait(&self) {
            if let Ok(rx) = self.release.lock() {
                let _ = rx.recv();
            }
        }
    }
    impl SecretBackend for Hung {
        fn get(&self, _: &str) -> Result<Option<SecretString>, PlatformError> {
            self.wait();
            Ok(None)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), PlatformError> {
            self.wait();
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), PlatformError> {
            self.wait();
            Ok(())
        }
    }

    #[tokio::test]
    async fn hung_keychain_times_out_and_caps_threads() {
        let (hung, release) = Hung::new();
        let kc = Keychain::new(Arc::new(hung)).with_timeout(Duration::from_millis(50));
        let acct = account(AccountKind::Token);
        // Every call times out; the hung calls keep their slots.
        for _ in 0..(MAX_CONCURRENT_CALLS + 1) {
            assert_eq!(kc.get(&acct).await.unwrap_err(), PlatformError::Timeout);
        }
        assert_eq!(kc.permits.available_permits(), 0);
        drop(release);
    }

    /// Read-back against the real OS keychain (KEY-1). Linux CI has no
    /// Secret Service, so this test is ignored there and runs on Windows CI
    /// and on a Linux desktop with `cargo test -- --ignored`.
    #[tokio::test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "needs a desktop keyring (Secret Service on the session bus)"
    )]
    async fn real_backend_reads_back() {
        let kc = Keychain::open_system().await.unwrap();
        let user = UserId::new(1).unwrap();
        let acct = KeychainAccount::new(AccountKind::Token, user, "keychain-test.invalid").unwrap();
        kc.set(
            &acct,
            SecretString::from("owncord-native test value".to_owned()),
        )
        .await
        .unwrap();
        let back = kc.get(&acct).await.unwrap().unwrap();
        assert_eq!(back.expose_secret(), "owncord-native test value");
        kc.delete(&acct).await.unwrap();
        assert!(kc.get(&acct).await.unwrap().is_none());
    }
}
