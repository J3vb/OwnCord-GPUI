//! The app's saved state on disk (section 11): certificate pins
//! (`pins.json`) and saved servers (`profiles.json`), loaded at start and
//! written through one [`PersistWriter`].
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

use owncord_persist::{AppPaths, DocFile, PersistWriter, PinFile, ProfileFile, WriterHandle};
use owncord_transport::{PinSink, PinSnapshot, PinStore};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::profiles::{ProfileSink, ProfileStore, SavedServer};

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
        Self {
            pins: Arc::new(pins),
            profiles: Arc::new(profiles),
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

    /// The directories and the writer, for the other saved files (voice
    /// identity pins, settings); `None` when nothing is saved this run.
    /// Their stores flush before [`Self::stop`] runs.
    #[must_use]
    pub fn disk(&self) -> Option<(&AppPaths, &WriterHandle)> {
        self.disk.as_ref().map(|(p, w)| (p, w))
    }

    /// The quit sequence's persist step: writes everything changed so far,
    /// then stops the writer. Later changes stay in memory.
    pub fn stop(&self) -> impl Future<Output = ()> + Send + 'static {
        let stop = self.stop.clone();
        async move {
            let Some(stop) = stop else { return };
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
