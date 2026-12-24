//! Tests of the keychain front end and its backend.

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
    let name = account(AccountKind::Identity);
    assert_eq!(KeychainAccount::parse(name.as_str()), Some(name));
    for bad in [
        "",
        "token",
        "token:7",
        "other:7@h",
        "token:x@h",
        "token:07@h",
    ] {
        assert_eq!(KeychainAccount::parse(bad), None, "{bad}");
    }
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
    let user = UserId::new(7).unwrap();
    // Every call times out; the hung calls keep their slots. Distinct
    // accounts, since calls for one account wait for each other.
    for i in 0..(MAX_CONCURRENT_CALLS + 1) {
        let acct =
            KeychainAccount::new(AccountKind::Token, user, &format!("h{i}.example")).unwrap();
        assert_eq!(kc.get(&acct).await.unwrap_err(), PlatformError::Timeout);
    }
    assert_eq!(kc.permits.available_permits(), 0);
    drop(release);
}

/// A map-backed store whose `set` waits for the test to release it.
struct GatedSet {
    values: Mutex<std::collections::HashMap<String, String>>,
    gate: Mutex<Receiver<()>>,
}
impl SecretBackend for GatedSet {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        let values = self.values.lock().unwrap();
        Ok(values.get(account).cloned().map(SecretString::from))
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        let _ = self.gate.lock().unwrap().recv();
        self.values
            .lock()
            .unwrap()
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.values.lock().unwrap().remove(account);
        Ok(())
    }
}

#[tokio::test]
async fn delete_after_a_timed_out_set_runs_after_it() {
    let (release, gate) = sync_channel(1);
    let backend = Arc::new(GatedSet {
        values: Mutex::default(),
        gate: Mutex::new(gate),
    });
    let quick = Keychain::new(backend).with_timeout(Duration::from_millis(50));
    let patient = quick.clone().with_timeout(Duration::from_secs(10));
    let acct = account(AccountKind::Token);

    // The write hangs (an unlock prompt, say) and the caller gives up.
    let set = quick.set(&acct, SecretString::from("tok".to_owned())).await;
    assert_eq!(set, Err(PlatformError::Timeout));
    // Sign-out deletes while the write is still in the OS call.
    let deleting = {
        let kc = patient.clone();
        let acct = acct.clone();
        tokio::spawn(async move { kc.delete(&acct).await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    release.send(()).unwrap();
    deleting.await.unwrap().unwrap();
    assert!(patient.get(&acct).await.unwrap().is_none());
}

/// The caller of the delete gave up too: it still runs, after the write
/// it was asked behind.
#[tokio::test]
async fn a_delete_nobody_waits_for_still_runs() {
    let (release, gate) = sync_channel(1);
    let backend = Arc::new(GatedSet {
        values: Mutex::default(),
        gate: Mutex::new(gate),
    });
    let kc = Keychain::new(backend).with_timeout(Duration::from_millis(50));
    let patient = kc.clone().with_timeout(Duration::from_secs(10));
    let acct = account(AccountKind::Password);

    let set = kc.set(&acct, SecretString::from("pw".to_owned())).await;
    assert_eq!(set, Err(PlatformError::Timeout));
    assert_eq!(kc.delete(&acct).await, Err(PlatformError::Timeout));
    release.send(()).unwrap();
    assert!(patient.get(&acct).await.unwrap().is_none());
}

/// Edge case: a delete waits behind a slow write, its caller gave up, and
/// a newer value was asked for since. The calls count in the order they
/// were made, so the newer value stays.
#[tokio::test]
async fn a_waiting_delete_leaves_a_newer_value() {
    let (release, gate) = sync_channel(2);
    let backend = Arc::new(GatedSet {
        values: Mutex::default(),
        gate: Mutex::new(gate),
    });
    let kc = Keychain::new(backend).with_timeout(Duration::from_millis(50));
    let patient = kc.clone().with_timeout(Duration::from_secs(10));
    let acct = account(AccountKind::Password);

    let old = kc.set(&acct, SecretString::from("old".to_owned())).await;
    assert_eq!(old, Err(PlatformError::Timeout));
    // Asked for one after the other, in one go: neither has run yet.
    let newer = SecretString::from("new".to_owned());
    let (deleted, set, ()) = tokio::join!(kc.delete(&acct), patient.set(&acct, newer), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        release.send(()).unwrap();
        release.send(()).unwrap();
    });
    assert_eq!(deleted, Err(PlatformError::Timeout));
    assert_eq!(set, Ok(()));
    let left = patient.get(&acct).await.unwrap().unwrap();
    assert_eq!(left.expose_secret(), "new");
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
