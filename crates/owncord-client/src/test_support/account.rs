//! An account whose keychain answers slowly, for sign-out and shutdown
//! tests above `owncord-client` (the app crates name neither the keychain
//! nor the transport).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::{AccountData, SignOutApi};
use owncord_platform::{AccountKind, Keychain, KeychainAccount, PlatformError, SecretBackend};
use owncord_proto::UserId;
use owncord_transport::TransportError;
use secrecy::SecretString;

/// An in-memory keychain backend where every call takes `delay`.
struct SlowBackend {
    delay: Duration,
    entries: Mutex<HashMap<String, String>>,
    deletes: AtomicUsize,
}

impl SlowBackend {
    fn wait(&self) {
        // The backend runs on the blocking pool: block for the delay.
        let (_tx, rx) = sync_channel::<()>(1);
        let _ = rx.recv_timeout(self.delay);
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SecretBackend for SlowBackend {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        self.wait();
        Ok(self.entries().get(account).cloned().map(SecretString::from))
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.wait();
        self.entries().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        self.wait();
        self.entries().remove(account);
        Ok(())
    }
}

/// A logout endpoint that always succeeds.
struct NoopLogout;

impl SignOutApi for NoopLogout {
    fn logout(
        &self,
        _token: SecretString,
    ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

/// An account with a token, password, outbox key and identity key stored
/// in a keychain whose every call takes `delay`.
pub struct SlowAccount {
    backend: Arc<SlowBackend>,
    user: UserId,
    host: String,
}

impl std::fmt::Debug for SlowAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlowAccount")
            .field("delay", &self.backend.delay)
            .finish_non_exhaustive()
    }
}

const KINDS: [AccountKind; 4] = [
    AccountKind::Token,
    AccountKind::Password,
    AccountKind::OutboxKey,
    AccountKind::Identity,
];

impl SlowAccount {
    /// The account of `user` on `host` with all four entries stored (none
    /// when `host` is not a valid keychain host).
    pub fn new(delay: Duration, user: UserId, host: &str) -> Self {
        let backend = Arc::new(SlowBackend {
            delay,
            entries: Mutex::default(),
            deletes: AtomicUsize::new(0),
        });
        for kind in KINDS {
            if let Ok(name) = KeychainAccount::new(kind, user, host) {
                backend
                    .entries()
                    .insert(name.as_str().to_owned(), "secret".to_owned());
            }
        }
        Self {
            backend,
            user,
            host: host.to_owned(),
        }
    }

    /// The `AccountData` for `ConnectParams::account` (no directories; a
    /// logout that succeeds).
    pub fn data(&self) -> AccountData {
        AccountData {
            api: Arc::new(NoopLogout),
            keychain: Keychain::new(Arc::clone(&self.backend) as Arc<dyn SecretBackend>),
            user: self.user,
            host: self.host.clone(),
            dirs: Vec::new(),
            blobs: None,
            warm: None,
        }
    }

    /// The entry kinds still stored, by their prefix (`token`, `password`,
    /// `outboxkey`, `identity`), in that order.
    pub fn stored(&self) -> Vec<&'static str> {
        let entries = self.backend.entries();
        KINDS
            .into_iter()
            .filter(|k| {
                KeychainAccount::new(*k, self.user, &self.host)
                    .is_ok_and(|n| entries.contains_key(n.as_str()))
            })
            .map(AccountKind::prefix)
            .collect()
    }

    /// Delete calls started so far.
    pub fn deletes_started(&self) -> usize {
        self.backend.deletes.load(Ordering::SeqCst)
    }
}
