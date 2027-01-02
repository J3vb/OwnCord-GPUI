//! The voice identity key and peer pins (section 9.4, D-51).
//!
//! The identity key lives in the keychain per `{host}:{userId}`
//! (`AccountKind::Identity`, KEY-6) as PKCS#8 base64; it is created on first
//! use. Peer pins live in `<data>/identity_pins.json`: read from memory,
//! written behind by one flusher task through the persist writer.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use owncord_crypto::IdentityKey;
use owncord_persist::{
    Access, DocFile, IdentityPinFile, MAX_IDENTITY_PIN_ENTRIES,
    MAX_IDENTITY_PIN_ENTRIES_PER_SERVER, MAX_IDENTITY_PIN_KEY_BYTES, MAX_IDENTITY_PIN_VALUE_BYTES,
    WriterError, WriterHandle,
};
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::UserId;
use owncord_voice_api::{IdentitySecret, PinBook, PinRead, PinWrite};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use tokio::sync::watch;

/// One get-or-create at a time: two sessions racing on a first sign-in
/// would each make a key and the later `set` would win, leaving one session
/// calling with a key the keychain no longer holds.
static IDENTITY_LOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    let _one_at_a_time = IDENTITY_LOAD.lock().await;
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
    /// Disk writes of the pin file that failed (the entry stays in memory
    /// and the next change or [`PeerPinStore::flush`] retries).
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

/// The pin file and the writer that stores it.
#[derive(Debug)]
struct Disk {
    doc: DocFile<IdentityPinFile>,
    writer: WriterHandle,
    /// The change count last handed to the writer.
    queued: u64,
}

/// What [`PeerPinStore::import`] did, in peers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeerPinImport {
    /// Pins added.
    pub added: usize,
    /// Peers already pinned here: their pin stayed.
    pub kept: usize,
    /// Malformed entries, or no room left.
    pub skipped: usize,
}

/// The peer pins could not take an import this run (unreadable or newer
/// file).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the voice pin file is not writable this run")]
pub struct PinImportRefused;

/// Every server's peer pins, shared by the sessions of one client.
#[derive(Debug)]
pub struct PeerPinStore {
    pins: Mutex<Pins>,
    changed: watch::Sender<u64>,
    counters: PinCounters,
    /// `None` in memory, or when the file was unreadable.
    disk: Option<tokio::sync::Mutex<Disk>>,
}

impl PeerPinStore {
    /// Pins kept in memory only (tests, a build without a data directory).
    pub fn in_memory() -> Arc<Self> {
        Arc::new(Self::with(BTreeMap::new(), false, false, None))
    }

    fn with(
        peers: BTreeMap<String, Arc<str>>,
        unreadable: bool,
        read_only: bool,
        disk: Option<Disk>,
    ) -> Self {
        Self {
            disk: disk.map(tokio::sync::Mutex::new),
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
        Self::open_with(path, writer, true)
    }

    /// As [`Self::open`]; `behind: false` starts no write-behind task, so
    /// only [`Self::flush`] writes (tests of the quit order).
    pub(crate) fn open_with(path: PathBuf, writer: WriterHandle, behind: bool) -> Arc<Self> {
        let store = match DocFile::<IdentityPinFile>::load(&path) {
            Ok(doc) => {
                let peers = doc
                    .value
                    .peers
                    .iter()
                    .map(|(k, v)| (k.clone(), Arc::from(v.as_str())))
                    .collect();
                let read_only = matches!(doc.access(), Access::ReadOnly { .. });
                let disk = Disk {
                    doc,
                    writer,
                    queued: 0,
                };
                Self::with(peers, false, read_only, Some(disk))
            }
            Err(e) => {
                tracing::warn!(error = %e, "voice identity pins unreadable; voice stays off");
                Self::with(BTreeMap::new(), true, false, None)
            }
        };
        let store = Arc::new(store);
        if behind && store.disk.is_some() {
            // Subscribed here, before any write can happen.
            let rx = store.changed.subscribe();
            // detached: ends with the store; after a panic a pin is written at quit.
            tokio::spawn(flush_pins(Arc::downgrade(&store), rx));
        }
        store
    }

    /// Puts every pin written so far on disk. The app calls this before it
    /// stops the persist writer, so a pin made just before exit is kept.
    ///
    /// # Errors
    ///
    /// The writer's error; the failure is also counted.
    pub async fn flush(&self) -> Result<(), WriterError> {
        let Some(disk) = &self.disk else {
            return Ok(());
        };
        let mut disk = disk.lock().await;
        let result = self.store_to(&mut disk).await;
        if result.is_err() {
            self.counters.write_failures.fetch_add(1, Ordering::Relaxed);
            tracing::warn!("voice identity pins not written; kept in memory");
        }
        result
    }

    /// Queues the newest pins if they changed since the last queued write,
    /// then waits until the writer has them on disk.
    async fn store_to(&self, disk: &mut Disk) -> Result<(), WriterError> {
        let changes = *self.changed.borrow();
        if changes != disk.queued {
            disk.doc.value.peers = self
                .lock()
                .peers
                .iter()
                .map(|(k, v)| (k.clone(), v.to_string()))
                .collect();
            let bytes = disk.doc.encode()?;
            disk.writer
                .write(disk.doc.path().to_path_buf(), bytes)
                .await?;
            disk.queued = changes;
        }
        disk.writer.flush().await
    }

    /// Whether the file could not be read: every read is `Unavailable` and
    /// every write refused this run (voice calls fail closed).
    pub fn unreadable(&self) -> bool {
        self.lock().unreadable
    }

    /// Whether the file was written by a newer build: read, never written.
    pub fn read_only(&self) -> bool {
        self.lock().read_only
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

    /// Adds peer pins copied from the current client (section 11.4) for
    /// peers with no pin here; a pin already here always stays. Values are
    /// that client's pin set text as is (D-53). Entries with an empty key or
    /// an over-long value are skipped, and nothing is added past the cap.
    /// Written behind like any other pin.
    ///
    /// # Errors
    ///
    /// [`PinImportRefused`] when this run's file is unreadable or newer:
    /// nothing could be kept.
    pub fn import(
        &self,
        found: &BTreeMap<String, String>,
    ) -> Result<PeerPinImport, PinImportRefused> {
        let mut out = PeerPinImport::default();
        let mut pins = self.lock();
        if pins.unreadable || pins.read_only {
            return Err(PinImportRefused);
        }
        for (key, value) in found {
            if key.is_empty()
                || key.len() > MAX_IDENTITY_PIN_KEY_BYTES
                || value.is_empty()
                || value.len() > MAX_IDENTITY_PIN_VALUE_BYTES
            {
                out.skipped += 1;
            } else if pins.peers.contains_key(key) {
                out.kept += 1;
            } else if no_room(&pins.peers, key) {
                out.skipped += 1;
            } else {
                pins.peers.insert(key.clone(), Arc::from(value.as_str()));
                out.added += 1;
            }
        }
        drop(pins);
        if out.added > 0 {
            self.changed.send_modify(|n| *n = n.wrapping_add(1));
        }
        Ok(out)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pins> {
        self.pins.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `key` would be a new entry that the store, or its server's share
/// of it, has no place for.
fn no_room<V>(peers: &BTreeMap<String, V>, key: &str) -> bool {
    fn server(key: &str) -> &str {
        key.rsplit_once(':').map_or(key, |(server, _)| server)
    }
    if peers.contains_key(key) {
        return false;
    }
    let prefix = format!("{}:", server(key));
    peers.len() >= MAX_IDENTITY_PIN_ENTRIES
        || peers
            .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter(|(k, _)| server(k) == server(key))
            .count()
            >= MAX_IDENTITY_PIN_ENTRIES_PER_SERVER
}

/// Writes the pin file after each change, newest content only, and waits
/// for the disk so a failed write is counted. Ends when the store is dropped.
async fn flush_pins(weak: std::sync::Weak<PeerPinStore>, mut rx: watch::Receiver<u64>) {
    while rx.changed().await.is_ok() {
        let Some(store) = weak.upgrade() else { return };
        if matches!(store.flush().await, Err(WriterError::Closed)) {
            return;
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
        let full = no_room(&pins.peers, &key);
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
    async fn each_server_has_its_own_share_of_the_pins() {
        let dir = scratch("share");
        let (writer, task) = PersistWriter::spawn();
        let store = PeerPinStore::open(dir.join("identity_pins.json"), writer);
        let found = (1..=MAX_IDENTITY_PIN_ENTRIES_PER_SERVER + 1)
            .map(|i| (format!("big.example.com:{i}"), "QUJD".to_owned()))
            .collect();
        let imported = store.import(&found).unwrap();
        assert_eq!(imported.added, MAX_IDENTITY_PIN_ENTRIES_PER_SERVER);
        assert_eq!(imported.skipped, 1);

        let full = store.book("big.example.com");
        assert!(matches!(
            full.write(uid(9_000), None, Arc::from("QUJD")),
            PinWrite::Refused
        ));
        let PinRead::Pinned(known) = full.read(uid(1)) else {
            panic!("kept")
        };
        assert!(matches!(
            full.write(uid(1), Some(known), Arc::from("REVG")),
            PinWrite::Stored
        ));
        for host in ["other.example.com", "big.example.com:8443"] {
            assert!(matches!(
                store.book(host).write(uid(9_000), None, Arc::from("QUJD")),
                PinWrite::Stored
            ));
        }
        drop((full, store));
        task.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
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
            let doc = DocFile::<IdentityPinFile>::load(&path).unwrap();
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
    async fn a_pin_written_just_before_exit_is_on_disk() {
        let dir = scratch("exit");
        let path = dir.join("identity_pins.json");
        let (writer, task) = PersistWriter::spawn();
        let store = PeerPinStore::open(path.clone(), writer.clone());
        let book = store.book("chat.example.com");
        assert!(matches!(
            book.write(uid(2), None, Arc::from("QUJD")),
            PinWrite::Stored
        ));
        store.flush().await.unwrap();
        writer.stop().await.unwrap();
        task.await.unwrap();
        let doc = DocFile::<IdentityPinFile>::load(&path).unwrap();
        assert_eq!(
            doc.value
                .peers
                .get("chat.example.com:2")
                .map(String::as_str),
            Some("QUJD")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_failed_disk_write_is_counted() {
        let dir = scratch("failing");
        let folder = dir.join("data");
        std::fs::create_dir_all(&folder).unwrap();
        let (writer, _task) = PersistWriter::spawn();
        let store = PeerPinStore::open(folder.join("identity_pins.json"), writer);
        // The folder becomes a plain file, so every write fails.
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"x").unwrap();
        let book = store.book("chat.example.com");
        assert!(matches!(
            book.write(uid(2), None, Arc::from("QUJD")),
            PinWrite::Stored
        ));
        assert!(store.flush().await.is_err());
        assert!(store.counters().write_failures.load(Ordering::Relaxed) >= 1);
        assert!(matches!(book.read(uid(2)), PinRead::Pinned(p) if &*p == "QUJD"));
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
    #[test]
    fn import_adds_missing_peers_and_keeps_pins_already_here() {
        let store = PeerPinStore::in_memory();
        let book = store.book("chat.example.com");
        assert!(matches!(
            book.write(uid(2), None, Arc::from("TUlORQ==")),
            PinWrite::Stored
        ));
        let mut found = BTreeMap::new();
        found.insert("chat.example.com:2".to_owned(), "VEhFSVJT".to_owned());
        found.insert("chat.example.com:3".to_owned(), "TkVX_-T0xE".to_owned());
        found.insert("chat.example.com:4".to_owned(), "A".repeat(513));
        found.insert(format!("{}:5", "h".repeat(330)), "QUJD".to_owned());
        let done = store.import(&found).unwrap();
        assert_eq!(
            done,
            PeerPinImport {
                added: 1,
                kept: 1,
                skipped: 2
            }
        );
        assert!(matches!(book.read(uid(2)), PinRead::Pinned(p) if &*p == "TUlORQ=="));
        assert!(matches!(book.read(uid(3)), PinRead::Pinned(p) if &*p == "TkVX_-T0xE"));
        assert!(matches!(book.read(uid(4)), PinRead::Unpinned));
        // A write that expected no pin for an imported peer conflicts and
        // the imported pin stays.
        assert!(matches!(
            book.write(uid(3), None, Arc::from("T1RIRVI=")),
            PinWrite::Conflict
        ));
        assert!(matches!(book.read(uid(3)), PinRead::Pinned(p) if &*p == "TkVX_-T0xE"));
    }

    #[tokio::test]
    async fn import_is_refused_when_the_pin_file_is_unreadable() {
        let dir = scratch("import-unreadable");
        let path = dir.join("identity_pins.json");
        std::fs::write(&path, b"{not json").unwrap();
        let (writer, _task) = PersistWriter::spawn();
        let store = PeerPinStore::open(path.clone(), writer);
        let mut found = BTreeMap::new();
        found.insert("chat.example.com:2".to_owned(), "QUJD".to_owned());
        assert_eq!(store.import(&found), Err(PinImportRefused));
        assert_eq!(std::fs::read(&path).unwrap(), b"{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
