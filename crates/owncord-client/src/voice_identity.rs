//! The voice identity key and peer pins (section 9.4, D-51).
//!
//! The identity key lives in the keychain per `{host}:{userId}`
//! (`AccountKind::Identity`, KEY-6) as PKCS#8 base64; it is created on first
//! use. Peer pins live in `<data>/identity_pins.json`: read from memory,
//! written behind by one flusher task through the persist writer.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use owncord_crypto::IdentityKey;
use owncord_persist::{
    Access, DocFile, IdentityPinFile, MAX_IDENTITY_PIN_ENTRIES, MAX_IDENTITY_PIN_VALUE_BYTES,
    WriterHandle,
};
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::UserId;
use owncord_voice_api::{IdentitySecret, PinBook, PinRead, PinWrite};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use tokio::sync::watch;

/// Why the identity key could not be loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IdentityError {
    /// The keychain refused a read or a write.
    #[error("the keychain is unavailable")]
    Keychain,
    /// The stored key does not parse. It is left as it is: a silent new
    /// key would show this device to every peer as a new device.
    #[error("the stored voice identity key is unreadable")]
    Unreadable,
    /// A new key could not be made.
    #[error("no voice identity key could be made")]
    Generate,
}

/// A loaded identity key: the secret for the engine and its public half.
pub struct LoadedIdentity {
    /// PKCS#8 of the key.
    pub secret: IdentitySecret,
    /// The public key, base64 (what `auth` and announces carry).
    pub public: String,
}

impl std::fmt::Debug for LoadedIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedIdentity")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

/// Loads the identity key of `user` on `host`, creating and storing one on
/// first use.
///
/// # Errors
///
/// [`IdentityError`]; the keychain entry is never overwritten.
pub async fn load_identity(
    keychain: &Keychain,
    user: UserId,
    host: &str,
) -> Result<LoadedIdentity, IdentityError> {
    let account = KeychainAccount::new(AccountKind::Identity, user, host)
        .map_err(|_| IdentityError::Keychain)?;
    let key = match keychain
        .get(&account)
        .await
        .map_err(|_| IdentityError::Keychain)?
    {
        Some(text) => IdentityKey::from_pkcs8_text(text.expose_secret())
            .map_err(|_| IdentityError::Unreadable)?,
        None => {
            let key = IdentityKey::generate().map_err(|_| IdentityError::Generate)?;
            let text = key.to_pkcs8_text().map_err(|_| IdentityError::Generate)?;
            keychain
                .set(&account, SecretString::from(text.as_str()))
                .await
                .map_err(|_| IdentityError::Keychain)?;
            key
        }
    };
    let der = key.to_pkcs8().map_err(|_| IdentityError::Generate)?;
    Ok(LoadedIdentity {
        secret: IdentitySecret::new(SecretSlice::from(der.to_vec())),
        public: key.public().to_base64(),
    })
}

/// Counters for diagnostics and tests.
#[derive(Debug, Default)]
pub struct PinCounters {
    /// Pin writes refused (store unreadable, newer file, caps).
    pub refused: AtomicU64,
    /// Disk writes of the pin file that failed (the entry stays in memory).
    pub write_failures: AtomicU64,
}

#[derive(Debug)]
struct Pins {
    peers: BTreeMap<String, Arc<str>>,
    /// The file could not be read: every read is `Unavailable`, every write
    /// refused (fail closed, E2E-5).
    unreadable: bool,
    /// Written by a newer build: readable, never written.
    read_only: bool,
}

/// Every server's peer pins, shared by the sessions of one client.
#[derive(Debug)]
pub struct PeerPinStore {
    pins: Mutex<Pins>,
    changed: watch::Sender<u64>,
    counters: PinCounters,
}

impl PeerPinStore {
    /// Pins kept in memory only (tests, a build without a data directory).
    pub fn in_memory() -> Arc<Self> {
        Arc::new(Self::with(BTreeMap::new(), false, false))
    }

    fn with(peers: BTreeMap<String, Arc<str>>, unreadable: bool, read_only: bool) -> Self {
        Self {
            pins: Mutex::new(Pins {
                peers,
                unreadable,
                read_only,
            }),
            changed: watch::Sender::new(0),
            counters: PinCounters::default(),
        }
    }

    /// Loads `path` and writes every change back through `writer`, from a
    /// task on the current runtime that ends with the writer. An unreadable
    /// file makes the store fail closed rather than start empty.
    pub fn open(path: PathBuf, writer: WriterHandle) -> Arc<Self> {
        let (store, doc) = match IdentityPinFile::load(&path) {
            Ok(doc) => {
                let peers = doc
                    .value
                    .peers
                    .iter()
                    .map(|(k, v)| (k.clone(), Arc::from(v.as_str())))
                    .collect();
                let read_only = matches!(doc.access(), Access::ReadOnly { .. });
                (Self::with(peers, false, read_only), Some(doc))
            }
            Err(e) => {
                tracing::warn!(error = %e, "voice identity pins unreadable; voice stays off");
                (Self::with(BTreeMap::new(), true, false), None)
            }
        };
        let store = Arc::new(store);
        if let Some(doc) = doc {
            // Subscribed here, before any write can happen.
            let rx = store.changed.subscribe();
            tokio::spawn(flush_pins(Arc::downgrade(&store), rx, doc, writer));
        }
        store
    }

    /// The counters.
    pub fn counters(&self) -> &PinCounters {
        &self.counters
    }

    /// The pins of peers on `host` (a server key), as the engine sees them.
    pub fn book(self: &Arc<Self>, host: &str) -> Arc<dyn PinBook> {
        Arc::new(HostPins {
            store: Arc::clone(self),
            host: host.to_owned(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pins> {
        self.pins.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Writes the pin file after each change, newest content only. Ends when
/// the store is dropped.
async fn flush_pins(
    weak: std::sync::Weak<PeerPinStore>,
    mut rx: watch::Receiver<u64>,
    mut doc: DocFile<IdentityPinFile>,
    writer: WriterHandle,
) {
    while rx.changed().await.is_ok() {
        let Some(store) = weak.upgrade() else { return };
        doc.value.peers = store
            .lock()
            .peers
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        let written = match doc.encode() {
            Ok(bytes) => writer.write(doc.path().to_path_buf(), bytes).await.is_ok(),
            Err(_) => false,
        };
        if !written {
            store
                .counters
                .write_failures
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!("voice identity pins not written; kept in memory");
        }
    }
}

#[derive(Debug)]
struct HostPins {
    store: Arc<PeerPinStore>,
    host: String,
}

impl HostPins {
    fn key(&self, user: UserId) -> String {
        owncord_parse::pins::identity_pin_key(&self.host, &user.get().to_string())
    }
}

impl PinBook for HostPins {
    fn read(&self, user: UserId) -> PinRead {
        let key = self.key(user);
        let pins = self.store.lock();
        if pins.unreadable {
            return PinRead::Unavailable;
        }
        pins.peers
            .get(&key)
            .map_or(PinRead::Unpinned, |p| PinRead::Pinned(Arc::clone(p)))
    }

    fn write(&self, user: UserId, expected: Option<Arc<str>>, new: Arc<str>) -> PinWrite {
        let key = self.key(user);
        let mut pins = self.store.lock();
        let full = !pins.peers.contains_key(&key) && pins.peers.len() >= MAX_IDENTITY_PIN_ENTRIES;
        if pins.unreadable || pins.read_only || full || new.len() > MAX_IDENTITY_PIN_VALUE_BYTES {
            drop(pins);
            self.store.counters.refused.fetch_add(1, Ordering::Relaxed);
            return PinWrite::Refused;
        }
        if pins.peers.get(&key) != expected.as_ref() {
            return PinWrite::Conflict;
        }
        pins.peers.insert(key, new);
        drop(pins);
        self.store.changed.send_modify(|n| *n = n.wrapping_add(1));
        PinWrite::Stored
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;
    use owncord_persist::PersistWriter;

    fn uid(id: i64) -> UserId {
        UserId::new(id).unwrap()
    }

    /// `tempfile` is owncord-persist's alone (check-deps): a scratch folder
    /// under the OS temp directory, removed by the test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oc-pins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn pins_are_per_host_and_written_behind() {
        let dir = scratch("written");
        let path = dir.join("identity_pins.json");
        let (writer, task) = PersistWriter::spawn();
        let store = PeerPinStore::open(path.clone(), writer.clone());
        let a = store.book("chat.example.com:443");
        let b = store.book("other.example.com");
        assert!(matches!(
            a.write(uid(2), None, Arc::from("QUJD")),
            PinWrite::Stored
        ));
        assert!(matches!(b.read(uid(2)), PinRead::Unpinned));
        assert!(matches!(a.read(uid(2)), PinRead::Pinned(p) if &*p == "QUJD"));
        let mut on_disk = None;
        for _ in 0..200 {
            writer.flush().await.unwrap();
            let doc = IdentityPinFile::load(&path).unwrap();
            if !doc.value.peers.is_empty() {
                on_disk = Some(doc.value.peers);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(
            on_disk
                .unwrap()
                .get("chat.example.com:2")
                .map(String::as_str),
            Some("QUJD")
        );
        writer.stop().await.unwrap();
        task.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_unreadable_file_fails_closed() {
        let dir = scratch("unreadable");
        let path = dir.join("identity_pins.json");
        std::fs::write(&path, b"{not json").unwrap();
        let (writer, _task) = PersistWriter::spawn();
        let store = PeerPinStore::open(path.clone(), writer);
        let book = store.book("chat.example.com");
        assert!(matches!(book.read(uid(2)), PinRead::Unavailable));
        assert!(matches!(
            book.write(uid(2), None, Arc::from("QUJD")),
            PinWrite::Refused
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
