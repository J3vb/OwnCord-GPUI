//! The app's saved state on disk (section 11): certificate pins
//! (`pins.json`), saved servers (`profiles.json`) and voice peer pins
//! (`identity_pins.json`, [`PeerPinStore`]), loaded at start and written
//! through one [`PersistWriter`].
//!
//! The stores call their sinks with their write lock held; a sink encodes
//! the document and leaves the bytes in a slot per file (a newer change
//! replaces older bytes not yet taken), then wakes one forwarding task that
//! hands them to the writer. The sink never waits, and each file's newest
//! state is the one written last. A file that is corrupt or
//! written by a newer client is left untouched: its store runs in memory
//! for this run and never saves, and [`Persistence::problems`] names it so
//! the user is told (TLS-12, section 11.2). Unreadable pins block sign-in
//! ([`Persistence::pins_blocked`]): an empty pin store would show a changed
//! certificate as a first use.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_persist::{
    AppPaths, DocFile, ImportStateFile, PersistWriter, PinFile, ProfileFile, WriterHandle,
};
use owncord_transport::{PinSink, PinSnapshot, PinStore};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::import::{ImportState, ImportStateSink};
use crate::profiles::{ProfileSink, ProfileStore, SavedServer};
use crate::voice_identity::PeerPinStore;

/// Where the files live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistRoot {
    /// The per-user directories of this OS.
    Discover,
    /// `config/`, `data/` and `cache/` under one folder (tests, portable
    /// runs).
    At(PathBuf),
}

/// Bytes waiting for the writer, newest per file.
#[derive(Default)]
struct Outbox {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
    wake: Notify,
}

impl Outbox {
    fn put(&self, path: PathBuf, bytes: Vec<u8>) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path, bytes);
        self.wake.notify_one();
    }

    fn take(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        std::mem::take(&mut *self.files.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Encodes a document after each change and leaves its bytes for the
/// writer.
struct DocSink<T: owncord_persist::Document> {
    doc: Mutex<DocFile<T>>,
    outbox: Arc<Outbox>,
}

impl<T: owncord_persist::Document> DocSink<T> {
    fn changed(&self, value: T) {
        let mut doc = self.doc.lock().unwrap_or_else(PoisonError::into_inner);
        doc.value = value;
        match doc.encode() {
            // After the persist step nobody takes the bytes: the change
            // stays in memory only.
            Ok(bytes) => self.outbox.put(doc.path().to_owned(), bytes),
            Err(e) => tracing::warn!(error = %e, "a saved file could not be encoded"),
        }
    }
}

impl PinSink for DocSink<PinFile> {
    fn pins_changed(&self, snapshot: &PinSnapshot) {
        self.changed(PinFile {
            certs: snapshot.certs.clone(),
            web_pki: snapshot.web_pki.clone(),
        });
    }
}

impl ImportStateSink for DocSink<ImportStateFile> {
    fn answered(&self, at: i64) {
        self.changed(ImportStateFile {
            answered_at: Some(at),
        });
    }
}

impl ProfileSink for DocSink<ProfileFile> {
    fn profiles_changed(&self, servers: &[SavedServer]) {
        self.changed(ProfileStore::to_file(servers));
    }
}

/// A saved file that did not load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedDoc {
    /// `pins.json`.
    Pins,
    /// `profiles.json`.
    Servers,
    /// `identity_pins.json` (voice peer pins). Unreadable: every call
    /// fails closed this run.
    IdentityPins,
}

/// Why a saved file did not load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadIssue {
    /// Corrupt, or values out of bounds.
    Unreadable,
    /// Written by a newer client: read, but never saved this run.
    Newer,
}

/// A saved file left as it is this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadProblem {
    /// Which file.
    pub doc: SavedDoc,
    /// What went wrong.
    pub issue: LoadIssue,
    /// Where it is.
    pub path: PathBuf,
}

/// The loaded stores and the writer behind them.
pub struct Persistence {
    /// Certificate pins.
    pub pins: Arc<PinStore>,
    /// Saved servers.
    pub profiles: Arc<ProfileStore>,
    /// Voice peer pins, for `ClientHandle::set_peer_pins`. Written behind
    /// through the same writer; [`Self::stop`] flushes them first.
    pub peer_pins: Arc<PeerPinStore>,
    /// Whether the one-time import was answered (`import.json`).
    pub import_state: Arc<ImportState>,
    stop: Option<mpsc::Sender<oneshot::Sender<()>>>,
    disk: Option<(AppPaths, WriterHandle)>,
    problems: Vec<LoadProblem>,
}

impl std::fmt::Debug for Persistence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Persistence")
            .field("on_disk", &self.stop.is_some())
            .finish_non_exhaustive()
    }
}

impl Persistence {
    /// Stores that last for this run only (tests, measurements).
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            pins: Arc::new(PinStore::new(None)),
            profiles: Arc::new(ProfileStore::new(None)),
            peer_pins: PeerPinStore::in_memory(),
            import_state: Arc::new(ImportState::new(None, None)),
            stop: None,
            disk: None,
            problems: Vec::new(),
        }
    }

    /// Loads both files under `root` and starts the writer on the current
    /// tokio runtime. Never fails: without usable directories everything
    /// stays in memory, and a file that cannot be loaded is kept as it is
    /// while its store runs in memory.
    ///
    /// Must be called inside a tokio runtime.
    #[must_use]
    pub fn open(root: &PersistRoot) -> Self {
        Self::open_with(root, true)
    }

    /// As [`Self::open`]; `pins_behind: false` opens the voice peer pins
    /// without their write-behind task (tests: only the quit step writes).
    fn open_with(root: &PersistRoot, pins_behind: bool) -> Self {
        let paths = match root {
            PersistRoot::Discover => AppPaths::discover(),
            PersistRoot::At(dir) => Ok(AppPaths::from_root(dir)),
        };
        let paths = match paths.and_then(|p| p.ensure_dirs().map(|()| p)) {
            Ok(p) => p,
            Err(e) => {
                tracing::error!(error = %e, "no data directory: nothing is saved this run");
                return Self::in_memory();
            }
        };
        let (writer, _task) = PersistWriter::spawn();
        let outbox = Arc::new(Outbox::default());
        let (stop, stop_rx) = mpsc::channel(1);
        tokio::spawn(forward(Arc::clone(&outbox), stop_rx, writer.clone()));
        let mut problems = Vec::new();
        let pins = load_pins(paths.pins_file(), &outbox, &mut problems);
        let profiles = load_profiles(paths.profiles_file(), &outbox, &mut problems);
        let import_state = Arc::new(load_import_state(paths.import_state_file(), &outbox));
        let pins_path = paths.identity_pins_file();
        let peer_pins = PeerPinStore::open_with(pins_path.clone(), writer.clone(), pins_behind);
        if peer_pins.unreadable() {
            problems.push(problem(
                SavedDoc::IdentityPins,
                LoadIssue::Unreadable,
                pins_path,
            ));
        } else if peer_pins.read_only() {
            problems.push(problem(SavedDoc::IdentityPins, LoadIssue::Newer, pins_path));
        }
        Self {
            pins: Arc::new(pins),
            profiles: Arc::new(profiles),
            peer_pins,
            import_state,
            stop: Some(stop),
            disk: Some((paths, writer)),
            problems,
        }
    }

    /// The saved files left as they are this run, for the user to see.
    #[must_use]
    pub fn problems(&self) -> &[LoadProblem] {
        &self.problems
    }

    /// Whether the pins could not be read: sign-in must not run, since
    /// every pinned server would look new.
    #[must_use]
    pub fn pins_blocked(&self) -> bool {
        self.problems
            .iter()
            .any(|p| p.doc == SavedDoc::Pins && p.issue == LoadIssue::Unreadable)
    }

    /// The directories and the writer, for the other saved files
    /// (settings); `None` when nothing is saved this run. Their stores
    /// flush before [`Self::stop`] runs.
    #[must_use]
    pub fn disk(&self) -> Option<(&AppPaths, &WriterHandle)> {
        self.disk.as_ref().map(|(p, w)| (p, w))
    }

    /// The quit sequence's persist step: writes everything changed so far,
    /// then stops the writer. Later changes stay in memory.
    ///
    /// The voice peer pins are flushed first, while the writer still takes
    /// writes, so a pin made just before quit (an announce verified as the
    /// window closed) reaches the disk; a flush already running is waited
    /// for, then the newest pins are written.
    pub fn stop(&self) -> impl Future<Output = ()> + Send + 'static {
        let stop = self.stop.clone();
        let peer_pins = Arc::clone(&self.peer_pins);
        async move {
            let Some(stop) = stop else { return };
            // A failure is counted and logged by the store; the pins stay
            // in memory and the stop goes on.
            let _ = peer_pins.flush().await;
            let (done, wait) = oneshot::channel();
            if stop.send(done).await.is_ok() {
                let _ = wait.await;
            }
        }
    }
}

fn problem(doc: SavedDoc, issue: LoadIssue, path: PathBuf) -> LoadProblem {
    LoadProblem { doc, issue, path }
}

fn load_pins(path: PathBuf, outbox: &Arc<Outbox>, problems: &mut Vec<LoadProblem>) -> PinStore {
    let unreadable = |problems: &mut Vec<LoadProblem>, path: PathBuf| {
        problems.push(problem(SavedDoc::Pins, LoadIssue::Unreadable, path));
        PinStore::new(None)
    };
    let doc = match PinFile::load(&path) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::error!(error = %e, "certificate pins not loaded; the file is left as it is");
            return unreadable(problems, path);
        }
    };
    let snapshot = PinSnapshot {
        certs: doc.value.certs.clone(),
        web_pki: doc.value.web_pki.clone(),
    };
    let writable = doc.access() == owncord_persist::Access::ReadWrite;
    let sink = writable.then(|| {
        Arc::new(DocSink {
            doc: Mutex::new(doc),
            outbox: Arc::clone(outbox),
        }) as Arc<dyn PinSink>
    });
    match PinStore::from_snapshot(snapshot, sink) {
        Ok(store) => {
            if !writable {
                tracing::warn!("certificate pins are from a newer version; not saved this run");
                problems.push(problem(SavedDoc::Pins, LoadIssue::Newer, path));
            }
            store
        }
        Err(e) => {
            tracing::error!(error = %e, "certificate pins not loaded; the file is left as it is");
            unreadable(problems, path)
        }
    }
}

/// The import answer. A file that does not load counts as answered and is
/// never written: the first-run offer stays away, and the link still works.
fn load_import_state(path: PathBuf, outbox: &Arc<Outbox>) -> ImportState {
    match DocFile::<ImportStateFile>::load(&path) {
        Ok(doc) if doc.access() == owncord_persist::Access::ReadWrite => {
            let at = doc.value.answered_at;
            let sink = Arc::new(DocSink {
                doc: Mutex::new(doc),
                outbox: Arc::clone(outbox),
            }) as Arc<dyn ImportStateSink>;
            ImportState::new(at, Some(sink))
        }
        Ok(doc) => ImportState::new(Some(doc.value.answered_at.unwrap_or(0)), None),
        Err(e) => {
            tracing::warn!(error = %e, "import answer not loaded; the file is left as it is");
            ImportState::new(Some(0), None)
        }
    }
}

fn load_profiles(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> ProfileStore {
    let doc = match ProfileFile::load(&path) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::error!(error = %e, "saved servers not loaded; the file is left as it is");
            let issue = match e {
                owncord_persist::PersistError::NewerVersion { .. } => LoadIssue::Newer,
                _ => LoadIssue::Unreadable,
            };
            problems.push(problem(SavedDoc::Servers, issue, path));
            return ProfileStore::new(None);
        }
    };
    let value = doc.value.clone();
    let writable = doc.access() == owncord_persist::Access::ReadWrite;
    if !writable {
        tracing::warn!("saved servers are from a newer version; not saved this run");
        problems.push(problem(SavedDoc::Servers, LoadIssue::Newer, path));
    }
    let sink = writable.then(|| {
        Arc::new(DocSink {
            doc: Mutex::new(doc),
            outbox: Arc::clone(outbox),
        }) as Arc<dyn ProfileSink>
    });
    ProfileStore::from_file(value, sink)
}

async fn forward(
    outbox: Arc<Outbox>,
    mut stop: mpsc::Receiver<oneshot::Sender<()>>,
    writer: WriterHandle,
) {
    loop {
        let done = tokio::select! {
            () = outbox.wake.notified() => None,
            done = stop.recv() => Some(done),
        };
        for (path, bytes) in outbox.take() {
            if writer.write(path, bytes).await.is_err() {
                tracing::warn!("the persist writer stopped; a change was not saved");
            }
        }
        if let Some(done) = done {
            if let Err(e) = writer.stop().await {
                tracing::warn!(error = %e, "a saved file could not be written at quit");
            }
            if let Some(done) = done {
                let _ = done.send(());
            }
            return;
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    /// A scratch folder under the OS temp directory, removed on drop
    /// (`tempfile` is owncord-persist's alone, check-deps).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("oc-persist-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A change made just before quit reaches the disk: the stop step
    /// drains every queued write first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn changes_before_the_stop_step_are_on_disk() {
        let dir = Scratch::new("stop");
        let root = PersistRoot::At(dir.path().to_owned());
        {
            let p = Persistence::open(&root);
            p.profiles
                .remember("a", "a:8443", "alice", None, 1)
                .unwrap();
            p.profiles.remember("b", "b", "bob", None, 2).unwrap();
            assert!(p.profiles.forget("a").is_some());
            p.stop().await;
            // After the stop, a change stays in memory only.
            p.profiles.remember("c", "c", "carol", None, 3).unwrap();
        }
        {
            let again = Persistence::open(&root);
            let keys: Vec<String> = again.profiles.list().into_iter().map(|s| s.key).collect();
            assert_eq!(keys, vec!["b".to_owned()]);
            again.stop().await;
        }
    }

    fn uid(id: i64) -> owncord_proto::UserId {
        owncord_proto::UserId::new(id).unwrap()
    }

    /// The pin text `identity_pins.json` under `dir` holds for `user` on
    /// `host`.
    fn peer_pin(dir: &std::path::Path, host: &str, user: i64) -> Option<String> {
        let file = AppPaths::from_root(dir).identity_pins_file();
        let doc = owncord_persist::IdentityPinFile::load(&file).unwrap();
        let key = owncord_parse::pins::identity_pin_key(host, &user.to_string());
        doc.value.peers.get(&key).cloned()
    }

    /// Edge case (a): a quit that races pin writes. A pin stored just
    /// before the persist step reaches the disk although the writer stops
    /// right after, also while the store's own write of an earlier pin is
    /// still running; a pin stored after the step stays in memory, and the
    /// store keeps answering.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn peer_pins_written_just_before_the_stop_step_are_on_disk() {
        use owncord_voice_api::{PinRead, PinWrite};
        let dir = Scratch::new("peer-pins");
        let root = PersistRoot::At(dir.path().to_owned());
        {
            let p = Persistence::open(&root);
            let book = p.peer_pins.book("chat.example.org");
            // The first write wakes the store's own flush, which runs on the
            // other worker while the next write and the stop come in.
            assert!(matches!(
                book.write(uid(2), None, Arc::from("QUJD")),
                PinWrite::Stored
            ));
            tokio::task::yield_now().await;
            assert!(matches!(
                book.write(uid(3), None, Arc::from("REVG")),
                PinWrite::Stored
            ));
            p.stop().await;
            assert!(matches!(
                book.write(uid(4), None, Arc::from("R0hJ")),
                PinWrite::Stored
            ));
            assert!(matches!(book.read(uid(4)), PinRead::Pinned(_)));
        }
        assert_eq!(
            peer_pin(dir.path(), "chat.example.org", 2).as_deref(),
            Some("QUJD")
        );
        assert_eq!(
            peer_pin(dir.path(), "chat.example.org", 3).as_deref(),
            Some("REVG")
        );
        assert_eq!(peer_pin(dir.path(), "chat.example.org", 4), None);
        {
            let again = Persistence::open(&root);
            let book = again.peer_pins.book("chat.example.org");
            assert!(matches!(book.read(uid(3)), PinRead::Pinned(p) if &*p == "REVG"));
            again.stop().await;
        }
    }

    /// The quit step's own flush, alone: with no write-behind task, a pin
    /// stored right before the step reaches the disk only because the step
    /// flushes the pins before it stops the writer.
    #[tokio::test]
    async fn the_stop_step_flushes_peer_pins_before_the_writer_stops() {
        use owncord_voice_api::PinWrite;
        let dir = Scratch::new("peer-pins-order");
        let root = PersistRoot::At(dir.path().to_owned());
        let p = Persistence::open_with(&root, false);
        let book = p.peer_pins.book("chat.example.org");
        assert!(matches!(
            book.write(uid(2), None, Arc::from("QUJD")),
            PinWrite::Stored
        ));
        p.stop().await;
        assert_eq!(
            peer_pin(dir.path(), "chat.example.org", 2).as_deref(),
            Some("QUJD")
        );
    }

    /// An unreadable `identity_pins.json` is named as a problem, voice
    /// fails closed (every pin read `Unavailable`), sign-in is not blocked
    /// and the file is left as it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unreadable_peer_pin_file_is_a_problem_and_fails_closed() {
        use owncord_voice_api::PinRead;
        let dir = Scratch::new("peer-pins-bad");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.identity_pins_file(), b"{not json").unwrap();
        let p = Persistence::open(&root);
        let docs: Vec<_> = p.problems().iter().map(|x| (x.doc, x.issue)).collect();
        assert_eq!(docs, [(SavedDoc::IdentityPins, LoadIssue::Unreadable)]);
        assert!(!p.pins_blocked());
        let book = p.peer_pins.book("chat.example.org");
        assert!(matches!(book.read(uid(2)), PinRead::Unavailable));
        p.stop().await;
        assert_eq!(
            std::fs::read(paths.identity_pins_file()).unwrap(),
            b"{not json"
        );
    }

    /// Pins load from disk and a change to them is written back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn pins_load_and_a_forget_is_saved() {
        let dir = Scratch::new("pins");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        let fp = owncord_transport::fingerprint_hex(b"cert");
        let body = format!(r#"{{"version":1,"certs":{{"chat.example.org":"{fp}"}}}}"#);
        std::fs::write(paths.pins_file(), body).unwrap();
        let addr = owncord_transport::ServerAddr::parse(
            "chat.example.org",
            owncord_transport::AddrPolicy::default(),
        )
        .unwrap();
        {
            let p = Persistence::open(&root);
            assert_eq!(p.pins.pin(addr.key()), Some(fp.clone()));
            p.pins.forget(addr.key());
            p.stop().await;
        }
        {
            let again = Persistence::open(&root);
            assert_eq!(again.pins.pin(addr.key()), None);
            again.stop().await;
        }
    }

    /// A corrupt file is never replaced: its store runs in memory and the
    /// bytes on disk stay as they were.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_corrupt_file_is_left_untouched() {
        let dir = Scratch::new("corrupt");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.profiles_file(), b"{not json").unwrap();
        std::fs::write(paths.pins_file(), br#"{"version":1,"certs":{"h":"zz"}}"#).unwrap();
        {
            let p = Persistence::open(&root);
            assert!(p.profiles.list().is_empty());
            assert!(p.pins_blocked());
            let docs: Vec<_> = p.problems().iter().map(|x| (x.doc, x.issue)).collect();
            assert_eq!(
                docs,
                [
                    (SavedDoc::Pins, LoadIssue::Unreadable),
                    (SavedDoc::Servers, LoadIssue::Unreadable)
                ]
            );
            p.profiles.remember("a", "a", "alice", None, 1).unwrap();
            p.stop().await;
        }
        assert_eq!(std::fs::read(paths.profiles_file()).unwrap(), b"{not json");
        assert_eq!(
            std::fs::read(paths.pins_file()).unwrap(),
            br#"{"version":1,"certs":{"h":"zz"}}"#
        );
    }

    /// A file from a newer version is read, named as a problem, and never
    /// written.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_newer_file_is_read_and_never_saved() {
        let dir = Scratch::new("newer");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        let body = br#"{"version":99,"servers":[],"later":true}"#;
        std::fs::write(paths.profiles_file(), body).unwrap();
        {
            let p = Persistence::open(&root);
            assert!(!p.pins_blocked());
            assert_eq!(p.problems().len(), 1);
            assert_eq!(p.problems()[0].doc, SavedDoc::Servers);
            assert_eq!(p.problems()[0].issue, LoadIssue::Newer);
            p.profiles.remember("a", "a", "alice", None, 1).unwrap();
            p.stop().await;
        }
        assert_eq!(std::fs::read(paths.profiles_file()).unwrap(), body);
    }
}
