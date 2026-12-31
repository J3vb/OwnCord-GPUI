//! The app's saved state on disk (section 11): certificate pins
//! (`pins.json`), saved servers (`profiles.json`), voice peer pins
//! (`identity_pins.json`, [`PeerPinStore`]), notification choices
//! (`notifications.json`, [`NotifyChoices`]), call volumes
//! (`peer_volumes.json`, [`PeerVolumeStore`]), trusted sites
//! (`trusted_sites.json`, [`TrustedSites`]) and settings (`settings.json`,
//! [`Persistence::attach_settings`]), loaded at start and written through
//! one [`PersistWriter`]. Settings and volume changes wait
//! [`SETTINGS_DEBOUNCE`] so a slider drag writes the file once.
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

mod optional;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_persist::{
    AppPaths, DocFile, ImportStateFile, NotifyChoicesFile, PeerVolumeFile, PersistError,
    PersistWriter, PinFile, ProfileFile, SettingsFile, ThemesFile, TrustedSitesFile, WriterHandle,
};
use owncord_transport::{PinSink, PinSnapshot, PinStore};
use serde_json::{Map, Value};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::games::GameStore;
use crate::import::{ImportState, ImportStateSink};
use crate::layout::{LayoutFile, LayoutSink};
use crate::notify_choices::{NotifyChoices, NotifyChoicesSink};
use crate::peer_volumes::{PeerVolumeSink, PeerVolumeStore};
use crate::players::PlayerStore;
use crate::profiles::{ProfileSink, ProfileStore};
use crate::saved_choices::ChoicesSink;
use crate::settings::{SettingsSink, SettingsStore, registry};
use crate::themes::{ThemeStore, ThemesSink};
use crate::trusted_sites::{TrustedSites, TrustedSitesSink};
use crate::voice_identity::PeerPinStore;

use optional::{
    load_games, load_layout, load_notify_choices, load_peer_volumes, load_players, load_themes,
    load_trusted_sites,
};

/// Where the files live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistRoot {
    /// The per-user directories of this OS.
    Discover,
    /// `config/`, `data/` and `cache/` under one folder (tests, portable
    /// runs).
    At(PathBuf),
}

impl PersistRoot {
    /// The folder with the saved state; `None` when the system names no home.
    #[must_use]
    pub fn data_dir(&self) -> Option<PathBuf> {
        match self {
            Self::Discover => AppPaths::discover().ok().map(|p| p.data_dir().to_owned()),
            Self::At(dir) => Some(AppPaths::from_root(dir).data_dir().to_owned()),
        }
    }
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
    fn state_changed(&self, file: &ImportStateFile) {
        self.changed(file.clone());
    }
}

impl NotifyChoicesSink for DocSink<NotifyChoicesFile> {
    fn choices_changed(&self, file: &NotifyChoicesFile) {
        self.changed(file.clone());
    }
}

impl ThemesSink for DocSink<ThemesFile> {
    fn themes_changed(&self, file: &ThemesFile) {
        self.changed(file.clone());
    }
}

impl<T: owncord_persist::Document + Clone + Send + 'static> ChoicesSink<T> for DocSink<T> {
    fn choices_changed(&self, file: &T) {
        self.changed(file.clone());
    }
}

impl ProfileSink for DocSink<ProfileFile> {
    fn profiles_changed(&self, file: ProfileFile) {
        self.changed(file);
    }
}

/// How long a settings change waits before it is written; later changes in
/// that time join the same write (section 11.2).
pub const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(500);

/// Saves a file that can change many times a second (a slider in
/// `settings.json` or `peer_volumes.json`, a window drag in `layout.json`):
/// the store's sink keeps the newest value and wakes a
/// task that writes it [`SETTINGS_DEBOUNCE`] later; the quit step writes what
/// is still waiting.
struct DebouncedSaver<T: owncord_persist::Document> {
    doc: Mutex<DocFile<T>>,
    pending: Mutex<Option<T>>,
    wake: Notify,
    outbox: Arc<Outbox>,
    /// The quit step ran: later changes stay in memory and the debounce
    /// task ends.
    stopped: AtomicBool,
}

impl<T: owncord_persist::Document + Send + 'static> DebouncedSaver<T> {
    /// A saver of `doc` and its debounce task, on the current runtime.
    fn spawn(doc: DocFile<T>, outbox: &Arc<Outbox>) -> Arc<Self> {
        let saver = Arc::new(Self {
            doc: Mutex::new(doc),
            pending: Mutex::new(None),
            wake: Notify::new(),
            outbox: Arc::clone(outbox),
            stopped: AtomicBool::new(false),
        });
        // detached: ends at the first change after `stopped`; a panic leaves the document to
        // the flush at quit.
        tokio::spawn(debounce(Arc::clone(&saver)));
        saver
    }

    fn changed(&self, value: T) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
        self.wake.notify_one();
    }

    /// Encodes the waiting value, if any, and leaves the bytes for the
    /// writer. The document lock is held throughout, so a flush that runs
    /// at quit waits for one already encoding and its bytes are in the
    /// outbox before the writer is told to stop.
    fn flush(&self) {
        let mut doc = self.doc.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(value) = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        doc.value = value;
        match doc.encode() {
            Ok(bytes) => self.outbox.put(doc.path().to_owned(), bytes),
            Err(e) => tracing::warn!(error = %e, "a saved file could not be encoded"),
        }
    }

    /// The quit step: writes what is waiting, then takes no more changes.
    fn finish(&self) {
        self.stopped.store(true, Ordering::Release);
        self.flush();
        self.wake.notify_one();
    }
}

impl SettingsSink for DebouncedSaver<SettingsFile> {
    fn settings_changed(&self, saved: &Map<String, Value>) {
        self.changed(SettingsFile {
            global: saved.clone(),
        });
    }
}

impl LayoutSink for DebouncedSaver<LayoutFile> {
    fn layout_changed(&self, file: &LayoutFile) {
        self.changed(file.clone());
    }
}

impl PeerVolumeSink for DebouncedSaver<PeerVolumeFile> {
    fn volumes_changed(&self, file: &PeerVolumeFile) {
        self.changed(file.clone());
    }
}

impl TrustedSitesSink for DebouncedSaver<TrustedSitesFile> {
    fn sites_changed(&self, file: &TrustedSitesFile) {
        self.changed(file.clone());
    }
}

async fn debounce<T: owncord_persist::Document + Send + 'static>(saver: Arc<DebouncedSaver<T>>) {
    loop {
        saver.wake.notified().await;
        if saver.stopped.load(Ordering::Acquire) {
            return;
        }
        tokio::time::sleep(SETTINGS_DEBOUNCE).await;
        saver.flush();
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
    /// `settings.json`. Unreadable: muted, no game or song shared and
    /// defaults for the rest this run, nothing saved.
    Settings,
    /// `notifications.json`. Unreadable: every server follows the global
    /// level.
    NotifyChoices,
    /// `layout.json`. Unreadable: the window starts as new.
    Layout,
    /// `peer_volumes.json`. Unreadable: everyone plays at the default.
    Volumes,
    /// `trusted_sites.json`. Unreadable: every link asks.
    TrustedSites,
    /// `themes.json`. Unreadable: only the built-in themes are there.
    Themes,
    /// `games.json`. Unreadable: no game is shared this run.
    Games,
    /// `players.json`. Unreadable: no song is shared this run.
    Players,
    /// A folder the saved files live in. Unreadable: none was loaded.
    Folders,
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
    /// The user's notification levels and mutes per server.
    pub notify_choices: Arc<NotifyChoices>,
    /// The window layout as loaded, and where its changes are saved.
    pub layout: (LayoutFile, Option<Arc<dyn LayoutSink>>),
    /// The user's own themes.
    pub themes: Arc<ThemeStore>,
    /// What the user decided about their games.
    pub games: Arc<GameStore>,
    /// What the user decided about their media players.
    pub players: Arc<PlayerStore>,
    /// The loaded `settings.json` values, for [`Self::attach_settings`].
    settings: Map<String, Value>,
    /// `None` when settings are not saved this run.
    settings_saver: Option<Arc<DebouncedSaver<SettingsFile>>>,
    /// `None` when the layout is not saved this run.
    layout_saver: Option<Arc<DebouncedSaver<LayoutFile>>>,
    /// How loud each person is played, for
    /// `ClientHandle::set_peer_volumes`.
    pub peer_volumes: Arc<PeerVolumeStore>,
    /// `None` when they are not saved this run.
    volumes_saver: Option<Arc<DebouncedSaver<PeerVolumeFile>>>,
    /// The sites whose links open without asking.
    pub trusted_sites: Arc<TrustedSites>,
    /// `None` when they are not saved this run.
    sites_saver: Option<Arc<DebouncedSaver<TrustedSitesFile>>>,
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
            import_state: Arc::new(ImportState::new(ImportStateFile::default(), None)),
            notify_choices: Arc::default(),
            layout: (LayoutFile::default(), None),
            themes: Arc::default(),
            games: Arc::default(),
            players: Arc::default(),
            settings: Map::new(),
            settings_saver: None,
            layout_saver: None,
            peer_volumes: Arc::default(),
            volumes_saver: None,
            trusted_sites: Arc::default(),
            sites_saver: None,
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
        Self::open_with(
            match root {
                PersistRoot::Discover => AppPaths::discover(),
                PersistRoot::At(dir) => Ok(AppPaths::from_root(dir)),
            },
            true,
        )
    }

    /// As [`Self::open`]; `pins_behind: false` opens the voice peer pins
    /// without their write-behind task (tests: only the quit step writes).
    fn open_with(paths: Result<AppPaths, PersistError>, pins_behind: bool) -> Self {
        let paths = match paths {
            Ok(p) => p,
            // The files may be there all the same (a network share that is
            // away), so this is told like a folder that can't be used.
            Err(e) => {
                tracing::error!(error = %e, "no data directory: nothing is loaded");
                return Self {
                    problems: vec![problem(
                        SavedDoc::Folders,
                        LoadIssue::Unreadable,
                        AppPaths::usual_place(),
                    )],
                    ..Self::in_memory()
                };
            }
        };
        match paths.ensure_dirs() {
            Ok(None) => {}
            Ok(Some(e)) => tracing::warn!(error = %e, "no cache directory this run"),
            Err((dir, e)) => {
                tracing::error!(error = %e, "a saved folder can't be used: nothing is loaded");
                return Self {
                    problems: vec![problem(SavedDoc::Folders, LoadIssue::Unreadable, dir)],
                    ..Self::in_memory()
                };
            }
        }
        let (writer, _task) = PersistWriter::spawn();
        let outbox = Arc::new(Outbox::default());
        let (stop, stop_rx) = mpsc::channel(1);
        // detached: ends when told to stop; after a panic changes wait in the outbox and are
        // not saved.
        tokio::spawn(forward(Arc::clone(&outbox), stop_rx, writer.clone()));
        let mut problems = Vec::new();
        let pins = load_pins(paths.pins_file(), &outbox, &mut problems);
        let profiles = load_profiles(paths.profiles_file(), &outbox, &mut problems);
        let import_state = Arc::new(load_import_state(paths.import_state_file(), &outbox));
        let (layout, layout_saver) = load_layout(paths.layout_file(), &outbox, &mut problems);
        let layout_sink = layout_saver
            .as_ref()
            .map(|s| Arc::clone(s) as Arc<dyn LayoutSink>);
        let notify_choices =
            load_notify_choices(paths.notifications_file(), &outbox, &mut problems);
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
        let (settings, settings_saver) =
            load_settings(paths.settings_file(), &outbox, &mut problems);
        let (peer_volumes, volumes_saver) =
            load_peer_volumes(paths.peer_volumes_file(), &outbox, &mut problems);
        let (trusted_sites, sites_saver) =
            load_trusted_sites(paths.trusted_sites_file(), &outbox, &mut problems);
        let themes = load_themes(&paths, &outbox, &mut problems);
        let games = load_games(&paths, &outbox, &mut problems);
        let players = load_players(&paths, &outbox, &mut problems);
        Self {
            pins: Arc::new(pins),
            profiles: Arc::new(profiles),
            peer_pins,
            import_state,
            notify_choices: Arc::new(notify_choices),
            layout: (layout, layout_sink),
            themes: Arc::new(themes),
            games: Arc::new(games),
            players: Arc::new(players),
            settings,
            settings_saver,
            layout_saver,
            peer_volumes: Arc::new(peer_volumes),
            volumes_saver,
            trusted_sites: Arc::new(trusted_sites),
            sites_saver,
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

    /// Whether the pins could not be read, alone or with their folder:
    /// sign-in must not run, since every pinned server would look new.
    #[must_use]
    pub fn pins_blocked(&self) -> bool {
        self.problems.iter().any(|p| {
            matches!(p.doc, SavedDoc::Pins | SavedDoc::Folders) && p.issue == LoadIssue::Unreadable
        })
    }

    /// Loads the saved settings into `store` and saves its later changes
    /// (unless the file could not be read or is from a newer version).
    /// Replaces whatever the store held: call it before anything changes a
    /// setting.
    pub fn attach_settings(&self, store: &SettingsStore) {
        let sink = self
            .settings_saver
            .as_ref()
            .map(|s| Arc::clone(s) as Arc<dyn SettingsSink>);
        let kept = store.load(&self.settings, sink);
        if kept > 0 {
            tracing::warn!(
                kept,
                "some saved settings were not read; they are kept as they are"
            );
        }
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
        let settings = self.settings_saver.clone();
        let layout = self.layout_saver.clone();
        let volumes = self.volumes_saver.clone();
        let sites = self.sites_saver.clone();
        async move {
            let Some(stop) = stop else { return };
            // Changes still inside their debounce wait go out now.
            if let Some(settings) = settings {
                settings.finish();
            }
            if let Some(layout) = layout {
                layout.finish();
            }
            if let Some(volumes) = volumes {
                volumes.finish();
            }
            if let Some(sites) = sites {
                sites.finish();
            }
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
    let doc = match DocFile::<PinFile>::load(&path) {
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
    let answered = || ImportStateFile {
        answered_at: Some(0),
        ..ImportStateFile::default()
    };
    match DocFile::<ImportStateFile>::load(&path) {
        Ok(doc) if doc.access() == owncord_persist::Access::ReadWrite => {
            let file = doc.value.clone();
            let sink = Arc::new(DocSink {
                doc: Mutex::new(doc),
                outbox: Arc::clone(outbox),
            }) as Arc<dyn ImportStateSink>;
            ImportState::new(file, Some(sink))
        }
        Ok(_) => ImportState::new(answered(), None),
        Err(e) => {
            tracing::warn!(error = %e, "import answer not loaded; the file is left as it is");
            ImportState::new(answered(), None)
        }
    }
}

fn load_profiles(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> ProfileStore {
    let doc = match DocFile::<ProfileFile>::load(&path) {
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

/// What holds while the user's settings are not known: nothing of theirs goes
/// out that they may have kept in. The rest is the default.
fn settings_unread() -> Map<String, Value> {
    let kept_in = [
        (registry::SELF_MUTED, true),
        (registry::SHARE_GAME, false),
        (registry::SHARE_MUSIC, false),
    ];
    (kept_in.into_iter())
        .map(|(key, on)| (key.to_owned(), Value::Bool(on)))
        .collect()
}

fn load_settings(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> (
    Map<String, Value>,
    Option<Arc<DebouncedSaver<SettingsFile>>>,
) {
    let doc = match DocFile::<SettingsFile>::load(&path) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::error!(error = %e, "settings not loaded; muted and on defaults this run, the file is left as it is");
            let issue = match e {
                owncord_persist::PersistError::NewerVersion { .. } => LoadIssue::Newer,
                _ => LoadIssue::Unreadable,
            };
            problems.push(problem(SavedDoc::Settings, issue, path));
            return (settings_unread(), None);
        }
    };
    let global = doc.value.global.clone();
    if doc.access() != owncord_persist::Access::ReadWrite {
        tracing::warn!("settings are from a newer version; not saved this run");
        problems.push(problem(SavedDoc::Settings, LoadIssue::Newer, path));
        return (global, None);
    }
    (global, Some(DebouncedSaver::spawn(doc, outbox)))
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
#[expect(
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
            let channel = owncord_proto::ChannelId::new(4).unwrap();
            p.notify_choices.set_mute("b", channel, None, 1);
            assert!(p.profiles.forget("a").is_some());
            p.stop().await;
            // After the stop, a change stays in memory only.
            p.profiles.remember("c", "c", "carol", None, 3).unwrap();
        }
        {
            let again = Persistence::open(&root);
            let keys: Vec<String> = again.profiles.list().into_iter().map(|s| s.key).collect();
            assert_eq!(keys, vec!["b".to_owned()]);
            assert_eq!(again.notify_choices.mutes("b", 1).len(), 1);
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
        let doc = DocFile::<owncord_persist::IdentityPinFile>::load(&file).unwrap();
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
        let p = Persistence::open_with(Ok(AppPaths::from_root(dir.path())), false);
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

    /// A data folder that can't be prepared holds the pins, so sign-in is
    /// off; a cache folder holds nothing saved.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn only_a_folder_of_saved_files_blocks_sign_in() {
        let dir = Scratch::new("folders");
        let root = PersistRoot::At(dir.path().to_owned());
        std::fs::write(dir.path().join("cache"), b"not a folder").unwrap();
        {
            let p = Persistence::open(&root);
            assert!(p.problems().is_empty());
            assert!(p.disk().is_some());
            p.stop().await;
        }
        std::fs::remove_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data"), b"not a folder").unwrap();
        let p = Persistence::open(&root);
        assert!(p.pins_blocked());
        assert!(p.disk().is_none());
        assert_eq!(p.problems()[0].doc, SavedDoc::Folders);
        assert_eq!(p.problems()[0].path, dir.path().join("data"));
    }

    /// No folder named by the system is told like a folder that can't be used.
    #[test]
    fn no_folder_from_the_system_blocks_sign_in() {
        let p = Persistence::open_with(Err(PersistError::NoHome), true);
        assert!(p.pins_blocked());
        assert_eq!(p.problems()[0].doc, SavedDoc::Folders);
        assert_eq!(p.problems()[0].path, AppPaths::usual_place());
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

    /// Edge case: whether the user was muted or shared their game or song is
    /// not known.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn unread_settings_start_muted_and_share_nothing() {
        let dir = Scratch::new("settings-bad");
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        let on = |p: &Persistence, key| {
            let store = SettingsStore::new();
            p.attach_settings(&store);
            store.bool(key)
        };
        for (body, muted) in [(&b"{not json"[..], true), (br#"{"version":1}"#, false)] {
            std::fs::write(paths.settings_file(), body).unwrap();
            let p = Persistence::open(&PersistRoot::At(dir.path().to_owned()));
            assert_eq!(on(&p, registry::SELF_MUTED), muted);
            assert_eq!(on(&p, registry::SHARE_GAME), !muted);
            assert_eq!(on(&p, registry::SHARE_MUSIC), !muted);
            assert_eq!(p.problems().is_empty(), !muted);
            p.stop().await;
            assert_eq!(std::fs::read(paths.settings_file()).unwrap(), body);
        }
    }

    /// Which games and players the user hid is not known then: nothing is
    /// shared.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn nothing_is_shared_when_its_choices_cannot_be_read() {
        let dir = Scratch::new("games");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        let game = crate::games::RunningGame {
            name: "Hades".into(),
            source: crate::games::GameSource::Manual,
            started_at_ms: 0,
        };
        let song = crate::players::Song {
            player_id: String::new(),
            player: "VLC".into(),
            title: "Song".into(),
            artist: String::new(),
            position_ms: 0,
            duration_ms: 0,
        };
        let body = br#"{"version":1,"hidden":["Doom"],"seen":[5]}"#;
        for (body, shared) in [
            (&body[..], false),
            (br#"{"version":1,"hidden":["Doom"]}"#, true),
        ] {
            let files = [paths.games_file(), paths.players_file()];
            for file in &files {
                std::fs::write(file, body).unwrap();
            }
            let p = Persistence::open(&root);
            assert_eq!(p.games.to_share(&game).is_some(), shared);
            assert_eq!(p.players.to_share(&song).is_some(), shared);
            for doc in [SavedDoc::Games, SavedDoc::Players] {
                let named = p.problems().iter().any(|x| x.doc == doc);
                assert_eq!(named, !shared, "{doc:?}");
            }
            p.stop().await;
            for file in &files {
                assert_eq!(std::fs::read(file).unwrap(), body);
            }
        }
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

    fn saved_settings(dir: &std::path::Path) -> Option<serde_json::Value> {
        let raw = std::fs::read(AppPaths::from_root(dir).settings_file()).ok()?;
        let doc: serde_json::Value = serde_json::from_slice(&raw).ok()?;
        doc.get("global").cloned()
    }

    fn theme(name: &str) -> crate::SettingValue {
        crate::SettingValue::Text(Arc::from(name))
    }

    /// Edge case: a volume dragged right before quit is saved for the next
    /// run; a file from a newer version is used and left as it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_volume_changed_just_before_quit_is_saved() {
        use owncord_voice_api::PeerVolume;
        let dir = Scratch::new("volumes");
        let root = PersistRoot::At(dir.path().to_owned());
        {
            let p = Persistence::open(&root);
            let volumes = p.peer_volumes.server("chat.example.org");
            for percent in [90, 70, 30] {
                volumes.set(uid(7), PeerVolume::new(percent).into());
            }
            p.stop().await;
        }
        let path = AppPaths::from_root(dir.path()).peer_volumes_file();
        {
            let p = Persistence::open(&root);
            let volumes = p.peer_volumes.server("chat.example.org");
            assert_eq!(volumes.get(uid(7)).volume.percent(), 30);
            p.stop().await;
        }
        let newer = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\"version\":1", "\"version\":9")
            .replace("\"version\": 1", "\"version\": 9");
        assert!(newer.contains('9'));
        std::fs::write(&path, &newer).unwrap();
        {
            let p = Persistence::open(&root);
            let volumes = p.peer_volumes.server("chat.example.org");
            assert_eq!(volumes.get(uid(7)).volume.percent(), 30);
            volumes.set(uid(7), PeerVolume::new(10).into());
            p.stop().await;
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    /// Edge case: a site trusted right before quit is trusted in the next
    /// run; an unreadable file is left as it is, and every link asks.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_trusted_site_is_there_in_the_next_run() {
        let dir = Scratch::new("sites");
        let root = PersistRoot::At(dir.path().to_owned());
        let p = Persistence::open(&root);
        p.trusted_sites.trust("github.com");
        p.stop().await;
        let p = Persistence::open(&root);
        assert!(p.trusted_sites.trusts("github.com"));
        p.stop().await;

        let path = AppPaths::from_root(dir.path()).trusted_sites_file();
        std::fs::write(&path, "{").unwrap();
        let p = Persistence::open(&root);
        assert!(p.trusted_sites.list().is_empty());
        p.trusted_sites.trust("example.com");
        p.stop().await;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    }

    /// Edge case: a change made inside the debounce wait, right before
    /// quit, is on disk after the stop step; a change after it is not.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_settings_change_just_before_quit_is_saved() {
        use crate::settings::registry::{FONT_SIZE, THEME};
        let dir = Scratch::new("settings-quit");
        let root = PersistRoot::At(dir.path().to_owned());
        {
            let p = Persistence::open(&root);
            let store = SettingsStore::new();
            p.attach_settings(&store);
            store.set(THEME, theme("midnight")).unwrap();
            store.set(FONT_SIZE, crate::SettingValue::Int(18)).unwrap();
            // Still inside the debounce wait: nothing written yet.
            assert_eq!(saved_settings(dir.path()), None);
            p.stop().await;
            store.set(THEME, theme("light")).unwrap();
        }
        assert_eq!(
            saved_settings(dir.path()),
            Some(serde_json::json!({ "appearance.theme": "midnight", "appearance.font_size": 18 }))
        );
        let again = Persistence::open(&root);
        let store = SettingsStore::new();
        again.attach_settings(&store);
        assert_eq!(store.get(THEME), Some(theme("midnight")));
        again.stop().await;
    }

    /// Edge case: the window is dragged right before quit. The last place is
    /// saved, and the drag itself did not write a file per step.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_window_moved_just_before_quit_is_saved() {
        let dir = Scratch::new("layout-quit");
        let root = PersistRoot::At(dir.path().to_owned());
        let file = AppPaths::from_root(dir.path()).layout_file();
        let p = Persistence::open(&root);
        let (mut layout, sink) = p.layout.clone();
        let sink = sink.unwrap();
        for x in 0..50 {
            layout.window = Some(crate::layout::WindowPlace {
                x,
                y: 10,
                width: 900,
                height: 600,
                maximized: false,
            });
            sink.layout_changed(&layout);
        }
        assert!(!file.exists(), "still inside the debounce wait");
        p.stop().await;
        let again = Persistence::open(&root);
        assert_eq!(again.layout.0, layout);
        again.stop().await;
    }

    /// A burst of changes is written once the wait is over, with the newest
    /// values.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn settings_are_written_after_the_debounce_wait() {
        use crate::settings::registry::FONT_SIZE;
        let dir = Scratch::new("settings-debounce");
        let root = PersistRoot::At(dir.path().to_owned());
        let p = Persistence::open(&root);
        let store = SettingsStore::new();
        p.attach_settings(&store);
        for size in 12..=20 {
            store
                .set(FONT_SIZE, crate::SettingValue::Int(size))
                .unwrap();
        }
        let deadline = tokio::time::Instant::now() + SETTINGS_DEBOUNCE * 10;
        while saved_settings(dir.path()).is_none() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            saved_settings(dir.path()),
            Some(serde_json::json!({ "appearance.font_size": 20 }))
        );
        p.stop().await;
    }

    /// Edge case: an unreadable `settings.json` is named as a problem, the
    /// store runs on defaults and the file is never overwritten, even after
    /// a change and the quit step.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unreadable_settings_file_is_left_as_it_is() {
        use crate::settings::registry::THEME;
        let dir = Scratch::new("settings-bad");
        let root = PersistRoot::At(dir.path().to_owned());
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.settings_file(), b"{not json").unwrap();
        let p = Persistence::open(&root);
        let docs: Vec<_> = p.problems().iter().map(|x| (x.doc, x.issue)).collect();
        assert_eq!(docs, [(SavedDoc::Settings, LoadIssue::Unreadable)]);
        assert!(!p.pins_blocked());
        let store = SettingsStore::new();
        p.attach_settings(&store);
        assert_eq!(store.get(THEME), Some(theme("gunmetal")));
        store.set(THEME, theme("light")).unwrap();
        p.stop().await;
        assert_eq!(std::fs::read(paths.settings_file()).unwrap(), b"{not json");
    }

    /// A `settings.json` from a newer version is read but never written,
    /// and one whose `global` has the wrong shape is unreadable and left
    /// as it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_newer_or_misshapen_settings_file_is_never_written() {
        use crate::settings::registry::THEME;
        for (name, body, issue, theme_seen) in [
            (
                "settings-newer",
                &br#"{"version":99,"global":{"appearance.theme":"light"}}"#[..],
                LoadIssue::Newer,
                "light",
            ),
            (
                "settings-shape",
                &br#"{"version":1,"global":[1]}"#[..],
                LoadIssue::Unreadable,
                "gunmetal",
            ),
        ] {
            let dir = Scratch::new(name);
            let root = PersistRoot::At(dir.path().to_owned());
            let paths = AppPaths::from_root(dir.path());
            paths.ensure_dirs().unwrap();
            std::fs::write(paths.settings_file(), body).unwrap();
            let p = Persistence::open(&root);
            let docs: Vec<_> = p.problems().iter().map(|x| (x.doc, x.issue)).collect();
            assert_eq!(docs, [(SavedDoc::Settings, issue)]);
            let store = SettingsStore::new();
            p.attach_settings(&store);
            assert_eq!(store.get(THEME), Some(theme(theme_seen)));
            store.set(THEME, theme("midnight")).unwrap();
            p.stop().await;
            assert_eq!(std::fs::read(paths.settings_file()).unwrap(), body);
        }
    }

    /// The files the app runs without are named too when they do not load or
    /// are from a newer version, and are left as they are.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn every_file_that_is_not_saved_is_named() {
        let dir = Scratch::new("named");
        let paths = AppPaths::from_root(dir.path());
        paths.ensure_dirs().unwrap();
        let files = [
            (SavedDoc::NotifyChoices, paths.notifications_file()),
            (SavedDoc::Layout, paths.layout_file()),
            (SavedDoc::Volumes, paths.peer_volumes_file()),
            (SavedDoc::TrustedSites, paths.trusted_sites_file()),
            (SavedDoc::Themes, paths.themes_file()),
            (SavedDoc::Games, paths.games_file()),
            (SavedDoc::Players, paths.players_file()),
        ];
        for (body, issue) in [
            (&br#"{"version":99}"#[..], LoadIssue::Newer),
            (&b"{not json"[..], LoadIssue::Unreadable),
        ] {
            for (_, path) in &files {
                std::fs::write(path, body).unwrap();
            }
            let p = Persistence::open(&PersistRoot::At(dir.path().to_owned()));
            for (doc, path) in &files {
                let of = |x: &&LoadProblem| x.doc == *doc;
                let found = p.problems().iter().find(of).unwrap();
                assert_eq!((found.issue, &found.path), (issue, path));
            }
            assert_eq!(p.problems().len(), files.len());
            assert!(!p.pins_blocked());
            p.stop().await;
            for (_, path) in &files {
                assert_eq!(std::fs::read(path).unwrap(), body);
            }
        }
    }
}
