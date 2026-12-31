//! One-time, read-only import from the current client (section 11.4, O-03,
//! D-180, D-183): its saved servers, certificate pins, voice peer pins and
//! the preferences that have a setting here, with the notification choices
//! per server, the volumes per person, the trusted sites, the games, the
//! user's own themes, the arrangement of the server tabs and the sidebar, and
//! the text left unsent.
//!
//! [`ImportSource::read`] reads the current client's own files in its app
//! data folder and never writes there. Its keychain entries (passwords,
//! tokens, its voice identity key) are never read: an imported server asks
//! for the password once. [`apply`] merges what was found into this app's
//! live stores, so the import and the app's own changes go through the same
//! locks and the same write path; an entry already here always stays.

mod choices;
mod consent;
mod drafts;
mod keys;
mod layout;
mod share;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use owncord_parse::pins::{
    cert_store_key, identity_pin_key, is_valid_cert_fingerprint, merge_identity_pin_slots,
};
use owncord_persist::{
    GamesFile, ImportStateFile, MAX_DOCUMENT_BYTES, MAX_IDENTITY_PIN_KEY_BYTES, MAX_PIN_KEY_BYTES,
    NotifyChoicesFile, PeerVolumeFile, PlayersFile, ThemesFile, WebStore, read_capped,
    read_web_store,
};
use owncord_transport::{AddrPolicy, PinImport, PinSnapshot, PinStore, ServerAddr};
use serde_json::{Map, Value};

use crate::games::{self, GameStore};
use crate::layout::FoundLayout;
use crate::notify_choices::{self, NotifyChoices};
use crate::peer_volumes::{self, PeerVolumeStore};
use crate::persistence::{LoadIssue, Persistence, SavedDoc};
use crate::players::{self, PlayerStore};
use crate::profiles::{ProfileImport, ProfileStore, SavedServer};
use crate::settings::{SettingValue, SettingsStore, registry};
use crate::sounds::{SoundGroup, SoundSwitch};
use crate::themes::{self, ThemeStore};
use crate::trusted_sites::{self, TrustedSites};
use crate::voice_identity::{PeerPinImport, PeerPinStore};

mod offer;

pub use drafts::FoundDrafts;

/// The current client's settings file, with [`PROFILES_KEY`].
pub const SETTINGS_FILE: &str = "settings.json";
/// The current client's certificate pins, keyed like ours.
pub const CERTS_FILE: &str = "certs.json";
/// The current client's public-CA renewal records.
pub const CERT_WEB_PKI_FILE: &str = "cert_web_pki.json";
/// The current client's voice peer pins.
pub const IDENTITY_PINS_FILE: &str = "identity_pins.json";
/// The settings key holding the saved-server envelope.
pub const PROFILES_KEY: &str = "owncord:profiles";
/// The saved-server envelope version this build reads.
const PROFILES_SCHEMA: u64 = 1;

/// What part of the current client's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPart {
    /// Saved servers.
    Servers,
    /// Certificate pins.
    CertPins,
    /// Voice peer pins.
    PeerPins,
    /// Preferences (the webview's `localStorage`).
    Settings,
}

/// Why a part was not imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportIssue {
    /// The current client's file could not be read or parsed.
    Unreadable,
    /// The current client's file is from a newer version than this build
    /// reads.
    Newer,
    /// This app's own file for the part is unreadable or newer this run, so
    /// nothing would be kept.
    NotSaved,
}

/// What [`ImportSource::read`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Saved servers, in the current client's order, one per server key.
    pub servers: Vec<SavedServer>,
    /// Certificate pins and renewal records under our server keys.
    pub cert_pins: PinSnapshot,
    /// Voice peer pins under `{server key}:{user id}`, one per peer.
    pub peer_pins: BTreeMap<String, String>,
    /// Preferences mapped onto our settings, valid for the registry.
    pub settings: Vec<(&'static str, SettingValue)>,
    /// Notification levels and mutes per server.
    pub notify: NotifyChoicesFile,
    /// Volumes and mutes per person, per server.
    pub volumes: PeerVolumeFile,
    /// The sites whose links open without asking.
    pub trusted_sites: Vec<String>,
    /// The user's games: added, hidden, renamed and seen.
    pub games: GamesFile,
    /// The user's media players: hidden and seen.
    pub players: PlayersFile,
    /// The user's own themes, and the one in use.
    pub themes: ThemesFile,
    /// How the server tabs and the sidebar were arranged. The view models own
    /// that here, so the app takes it over for the servers that were added.
    pub layout: FoundLayout,
    /// The text left unsent.
    pub drafts: FoundDrafts,
    /// Entries left out: malformed, or two spellings of one server with
    /// different certificate pins.
    pub dropped: usize,
    /// Parts that could not be read.
    pub issues: Vec<(ImportPart, ImportIssue)>,
}

impl Found {
    /// Whether there is nothing to import.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
            && self.cert_pins.certs.is_empty()
            && self.peer_pins.is_empty()
            && self.settings.is_empty()
            && self.notify.servers.is_empty()
            && self.volumes == PeerVolumeFile::default()
            && self.trusted_sites.is_empty()
            && self.games == GamesFile::default()
            && self.players == PlayersFile::default()
            && self.themes.themes.is_empty()
    }
}

/// What [`apply`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Saved servers.
    pub servers: ProfileImport,
    /// Certificate pins.
    pub cert_pins: PinImport,
    /// Voice peer pins.
    pub peer_pins: PeerPinImport,
    /// Settings brought over; one the user already set here stays.
    pub settings: usize,
    /// Entries left out while reading (see [`Found::dropped`]).
    pub dropped: usize,
    /// Parts not imported, and why.
    pub issues: Vec<(ImportPart, ImportIssue)>,
}

/// Receives every change of the import's state, to queue a disk write.
pub trait ImportStateSink: Send + Sync + 'static {
    /// The state is `file` now.
    fn state_changed(&self, file: &ImportStateFile);
}

/// Whether the user answered the one-time import (imported, or chose Not
/// now), so the first-run offer is shown once, and the servers whose unsent
/// text still waits for a sign-in.
pub struct ImportState {
    file: std::sync::Mutex<ImportStateFile>,
    sink: Option<Arc<dyn ImportStateSink>>,
}

impl std::fmt::Debug for ImportState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportState")
            .field("answered", &self.answered())
            .finish_non_exhaustive()
    }
}

impl ImportState {
    /// The state loaded from disk, written through `sink`.
    #[must_use]
    pub fn new(file: ImportStateFile, sink: Option<Arc<dyn ImportStateSink>>) -> Self {
        Self {
            file: std::sync::Mutex::new(file),
            sink,
        }
    }

    /// Whether the import was answered.
    #[must_use]
    pub fn answered(&self) -> bool {
        self.lock().answered_at.is_some()
    }

    /// Records the answer at `now` (unix seconds); a later answer keeps
    /// the first time.
    pub fn answer(&self, now: i64) {
        self.change(|file| {
            file.answered_at.get_or_insert(now);
        });
    }

    fn change(&self, f: impl FnOnce(&mut ImportStateFile)) {
        let mut file = self.lock();
        let before = file.clone();
        f(&mut file);
        if let Some(sink) = self.sink.as_ref().filter(|_| *file != before) {
            sink.state_changed(&file);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ImportStateFile> {
        self.file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The current client's app data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSource {
    dir: PathBuf,
    web_stores: Vec<WebStore>,
}

impl ImportSource {
    /// The current client's folder on this machine, when it exists.
    #[must_use]
    pub fn discover() -> Option<Self> {
        owncord_persist::current_client_data_dir()
            .filter(|d| d.is_dir())
            .map(|dir| Self {
                dir,
                web_stores: owncord_persist::current_client_web_stores(),
            })
    }

    /// A folder laid out like the current client's (tests, a copy), with
    /// its webview storage inside it.
    #[must_use]
    pub fn at(dir: PathBuf) -> Self {
        let web_stores = owncord_persist::web_stores_in(std::slice::from_ref(&dir));
        Self { dir, web_stores }
    }

    /// The folder read.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads the current client's files. Never writes; a missing file is
    /// an empty part, and a part that cannot be read is listed in
    /// [`Found::issues`] while the others are still read.
    #[must_use]
    pub fn read(&self) -> Found {
        let mut found = Found::default();
        let mut window = Vec::new();
        match read_map(&self.dir.join(SETTINGS_FILE)) {
            Ok(settings) => {
                window = WINDOW_KEYS
                    .iter()
                    .filter_map(|(theirs, ours)| Some((*ours, settings.get(*theirs)?.as_bool()?)))
                    .map(|(key, on)| (key, SettingValue::Bool(on)))
                    .collect();
                match read_servers(settings.get(PROFILES_KEY)) {
                    Ok((servers, dropped)) => {
                        found.servers = servers;
                        found.dropped += dropped;
                    }
                    Err(issue) => found.issues.push((ImportPart::Servers, issue)),
                }
            }
            Err(issue) => found.issues.push((ImportPart::Servers, issue)),
        }
        match read_map(&self.dir.join(CERTS_FILE)) {
            Ok(certs) => {
                let (pins, dropped) = cert_map(&certs);
                found.cert_pins.certs = pins;
                found.dropped += dropped;
                // Losing the renewal records only means the next public-CA
                // renewal asks again.
                if let Ok(records) = read_map(&self.dir.join(CERT_WEB_PKI_FILE)) {
                    let (records, _) = cert_map(&records);
                    found.cert_pins.web_pki = records
                        .into_iter()
                        .filter(|(k, v)| found.cert_pins.certs.get(k) == Some(v))
                        .collect();
                }
            }
            Err(issue) => found.issues.push((ImportPart::CertPins, issue)),
        }
        match read_map(&self.dir.join(IDENTITY_PINS_FILE)) {
            Ok(peers) => {
                let (pins, dropped) = peer_map(&peers);
                found.peer_pins = pins;
                found.dropped += dropped;
            }
            Err(issue) => found.issues.push((ImportPart::PeerPins, issue)),
        }
        // Oldest store first, so the newest value of a key wins.
        let mut prefs = BTreeMap::new();
        let mut unreadable = false;
        for store in &self.web_stores {
            match read_web_store(store, PREFS_PREFIX) {
                Ok(entries) => prefs.extend(entries),
                Err(e) => {
                    tracing::warn!(error = %e, "the current client's preferences could not be read");
                    unreadable = true;
                }
            }
        }
        if unreadable {
            found
                .issues
                .push((ImportPart::Settings, ImportIssue::Unreadable));
        }
        found.settings = map_settings(&prefs);
        let parsed = prefs
            .iter()
            .filter_map(|(k, v)| {
                let name = k.strip_prefix(PREF)?;
                Some((name.to_owned(), serde_json::from_str(v).ok()?))
            })
            .collect();
        let now = jiff::Timestamp::now();
        found.notify = notify_choices::from_current_client(
            &parsed,
            |host| server_key(host).map(|(key, _)| key),
            now.as_millisecond(),
        );
        consent::put_on(&mut found.servers, parsed.get("externalContentConsent"));
        found.layout = layout::read(&prefs);
        found.drafts = drafts::read(&prefs, now);
        found.volumes =
            peer_volumes::from_current_client(&parsed, |host| server_key(host).map(|(key, _)| key));
        found.games = games::from_current_client(&parsed);
        found.players = players::from_current_client(&parsed);
        let base = found
            .settings
            .iter()
            .find_map(|(key, value)| match value {
                SettingValue::Text(name) if *key == registry::THEME => Some(&**name),
                _ => None,
            })
            .unwrap_or(registry::DEFAULT_THEME);
        // One still on trial there was not kept.
        let active = prefs
            .get(OWN_THEME_KEY)
            .filter(|_| !prefs.contains_key(OWN_THEME_TRIAL_KEY));
        found.themes = themes::from_current_client(
            prefs.get(OWN_THEMES_KEY).map(String::as_str),
            active.map(String::as_str),
            base,
        );
        found.settings.extend(window);
        found.trusted_sites =
            trusted_sites::from_current_client(prefs.get(TRUSTED_SITES_KEY).map(String::as_str));
        found
    }
}

/// Merges `found` into the live stores of `persistence`; see
/// [`ImportTarget::apply`].
#[must_use]
pub fn apply(found: &Found, persistence: &Persistence) -> ImportReport {
    ImportTarget::new(persistence).apply(found)
}

/// The live stores an import goes into, and whether each part would be
/// kept this run.
#[derive(Debug, Clone)]
pub struct ImportTarget {
    profiles: Arc<ProfileStore>,
    pins: Arc<PinStore>,
    peer_pins: Arc<PeerPinStore>,
    state: Arc<ImportState>,
    notify: Arc<NotifyChoices>,
    volumes: Arc<PeerVolumeStore>,
    trusted_sites: Arc<TrustedSites>,
    games: Arc<GameStore>,
    players: Arc<PlayerStore>,
    themes: Arc<ThemeStore>,
    settings: Option<Arc<SettingsStore>>,
    servers_blocked: bool,
    pins_blocked: bool,
    settings_blocked: bool,
    notify_blocked: bool,
    volumes_blocked: bool,
    sites_blocked: bool,
    themes_blocked: bool,
    games_blocked: bool,
    players_blocked: bool,
    peer_pins_blocked: bool,
}

impl ImportTarget {
    /// The stores of `persistence`.
    #[must_use]
    pub fn new(persistence: &Persistence) -> Self {
        // A folder that can't be used keeps nothing of an import.
        let folders = persistence
            .problems()
            .iter()
            .any(|p| p.doc == SavedDoc::Folders);
        let blocked = |doc: SavedDoc| {
            folders
                || persistence.problems().iter().any(|p| {
                    p.doc == doc && matches!(p.issue, LoadIssue::Unreadable | LoadIssue::Newer)
                })
        };
        Self {
            profiles: Arc::clone(&persistence.profiles),
            pins: Arc::clone(&persistence.pins),
            peer_pins: Arc::clone(&persistence.peer_pins),
            state: Arc::clone(&persistence.import_state),
            notify: Arc::clone(&persistence.notify_choices),
            volumes: Arc::clone(&persistence.peer_volumes),
            trusted_sites: Arc::clone(&persistence.trusted_sites),
            games: Arc::clone(&persistence.games),
            players: Arc::clone(&persistence.players),
            themes: Arc::clone(&persistence.themes),
            settings: None,
            servers_blocked: blocked(SavedDoc::Servers),
            pins_blocked: blocked(SavedDoc::Pins),
            settings_blocked: blocked(SavedDoc::Settings),
            notify_blocked: blocked(SavedDoc::NotifyChoices),
            volumes_blocked: blocked(SavedDoc::Volumes),
            sites_blocked: blocked(SavedDoc::TrustedSites),
            themes_blocked: blocked(SavedDoc::Themes),
            games_blocked: blocked(SavedDoc::Games),
            players_blocked: blocked(SavedDoc::Players),
            peer_pins_blocked: folders,
        }
    }

    /// Imports preferences into `settings` too (the store
    /// `Persistence::attach_settings` saves).
    #[must_use]
    pub fn with_settings(mut self, settings: Arc<SettingsStore>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Whether the import was answered (imported, or Not now).
    #[must_use]
    pub fn answered(&self) -> bool {
        self.state.answered()
    }

    /// Records Not now: the first-run offer is not shown again.
    pub fn decline(&self) {
        self.state.answer(jiff::Timestamp::now().as_second());
    }

    /// Merges `found` into the live stores and records the import as
    /// answered, unless the servers could not be kept this run. A part whose
    /// own file is unreadable or newer this run is not imported
    /// ([`ImportIssue::NotSaved`]), so nothing shown is lost at quit.
    #[must_use]
    pub fn apply(&self, found: &Found) -> ImportReport {
        let mut report = ImportReport {
            dropped: found.dropped,
            issues: found.issues.clone(),
            ..ImportReport::default()
        };
        if !found.servers.is_empty() {
            if self.servers_blocked {
                report
                    .issues
                    .push((ImportPart::Servers, ImportIssue::NotSaved));
            } else {
                report.servers = self.profiles.import(&found.servers);
                (self.state).wait_for_drafts(&report.servers.added_keys, &found.drafts);
            }
        }
        if !found.cert_pins.certs.is_empty() {
            if self.pins_blocked {
                report
                    .issues
                    .push((ImportPart::CertPins, ImportIssue::NotSaved));
            } else {
                report.cert_pins = self.pins.import(&found.cert_pins);
            }
        }
        if !found.peer_pins.is_empty() {
            let done = (!self.peer_pins_blocked)
                .then(|| self.peer_pins.import(&found.peer_pins).ok())
                .flatten();
            match done {
                Some(done) => report.peer_pins = done,
                None => report
                    .issues
                    .push((ImportPart::PeerPins, ImportIssue::NotSaved)),
            }
        }
        let choices = self.take_choices(found);
        report.settings = choices.taken;
        if choices.left {
            (report.issues).push((ImportPart::Settings, ImportIssue::NotSaved));
        }
        // An import whose servers could not be kept is not an answer: the
        // offer comes back on the next start.
        let kept = !report
            .issues
            .contains(&(ImportPart::Servers, ImportIssue::NotSaved));
        if kept {
            self.state.answer(jiff::Timestamp::now().as_second());
        }
        tracing::info!(
            servers = report.servers.added,
            cert_pins = report.cert_pins.added,
            peer_pins = report.peer_pins.added,
            settings = report.settings,
            dropped = report.dropped,
            issues = report.issues.len(),
            "imported from the current client"
        );
        report
    }
}

/// The current client's preference keys in its webview `localStorage`.
const PREFS_PREFIX: &str = "owncord:";
/// A preference: `owncord:settings:<name>`, its value JSON.
const PREF: &str = "owncord:settings:";
/// The chosen theme, stored as plain text.
const THEME_KEY: &str = "owncord:theme:active";
/// The user's own themes, a JSON list.
const OWN_THEMES_KEY: &str = "owncord:theme:custom:list";
/// The id of the one in use, stored as plain text.
const OWN_THEME_KEY: &str = "owncord:theme:custom:active";
/// There while the one in use waits for the user to keep it.
const OWN_THEME_TRIAL_KEY: &str = "owncord:theme:custom:trial";
/// The sites whose links open without asking, a JSON list.
const TRUSTED_SITES_KEY: &str = "owncord:trustedLinkDomains";
/// What its native side keeps in [`SETTINGS_FILE`], and our key for it.
const WINDOW_KEYS: [(&str, &str); 2] = [
    ("owncord:window:minimizeToTray", registry::CLOSE_TO_TRAY),
    ("owncord:window:startMinimized", registry::START_MINIMIZED),
];

/// Sets the settings the user has not set here; returns how many.
fn import_settings(store: &SettingsStore, settings: &[(&'static str, SettingValue)]) -> usize {
    let unset: Vec<(&str, SettingValue)> = settings
        .iter()
        .filter(|(key, _)| !store.is_set(key))
        .map(|(key, value)| (*key, value.clone()))
        .collect();
    match store.set_many(&unset) {
        Ok(_) => unset.len(),
        Err(e) => {
            tracing::warn!(error = ?e, "imported settings were refused");
            0
        }
    }
}

/// Our settings for the current client's preferences. A preference with
/// no setting here, or a value our registry refuses, is left out.
/// Microphone, speaker and camera choices are browser device ids, which
/// name nothing here, so they stay behind.
fn map_settings(prefs: &BTreeMap<String, String>) -> Vec<(&'static str, SettingValue)> {
    let pref = |name: &str| -> Option<Value> {
        serde_json::from_str(prefs.get(&format!("{PREF}{name}"))?).ok()
    };
    let flag = |name: &str| pref(name).and_then(|v| v.as_bool()).map(SettingValue::Bool);
    // A finite number, clamped like the current client clamps it.
    let number = |name: &str, low: f64, high: f64| {
        pref(name)
            .and_then(|v| v.as_f64())
            .filter(|n| n.is_finite())
            .map(|n| n.clamp(low, high).round())
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to a small range and rounded"
    )]
    let int = |n: f64| SettingValue::Int(n as i64);
    let whole = |name: &str, low: f64, high: f64| number(name, low, high).map(int);
    let dm_call_height = whole("dmCallHeight", 0.0, 2000.0);
    let call_chat_width = whole("callChatWidth", 280.0, 640.0);
    let voice_buffer = whole("sileroBufferMs", 0.0, 300.0);
    // A key that can go with Ctrl+Shift here too; its codes are the same.
    let shortcut_key = |name: &str| {
        let vk = i32::try_from(pref(name)?.as_i64()?).ok()?;
        let key = owncord_platform::global_keys::KeyCode::shortcut(vk)?;
        Some(SettingValue::Int(i64::from(key.vk())))
    };
    // A saved key without a saved mode means push-to-talk there.
    let talk_key = pref("pttVk")
        .and_then(|v| i32::try_from(v.as_i64()?).ok())
        .and_then(owncord_platform::global_keys::KeyCode::push_to_talk);
    let input_mode = match pref("inputMode").as_ref().and_then(|v| v.as_str()) {
        Some("vad") => Some(registry::VOICE_ACTIVITY),
        Some("ptt") => Some(registry::PUSH_TO_TALK),
        _ => talk_key.map(|_| registry::PUSH_TO_TALK),
    };
    let text = |v: &str| SettingValue::Text(Arc::from(v));
    // As it was written; the registry refuses what we do not have.
    let word = |name: &str| pref(name)?.as_str().map(text);
    let theme = prefs
        .get(THEME_KEY)
        .cloned()
        .or_else(|| pref("theme").and_then(|v| v.as_str().map(str::to_owned)));
    let name = |key: &str| pref(key).and_then(|v| v.as_str().map(str::to_owned));
    let share = share::Share {
        mode: name("screenShareMode"),
        quality: name("screenShareQuality"),
        fps: pref("screenShareFps").and_then(|v| v.as_u64()),
    }
    .filled();
    // As it was drawn there: Log exists only in Command Deck, whose own
    // default it is. Nothing chosen keeps our default.
    let deck = name("screenLayout").as_deref() == Some("deck");
    let compact = pref("compactMode").and_then(|v| v.as_bool());
    let density = match (name("chatDensity").as_deref(), compact) {
        (Some("log"), _) if deck => Some("log"),
        (_, Some(true)) => Some("compact"),
        (Some("cosy"), _) => Some("cosy"),
        _ if deck => Some("log"),
        (_, Some(false)) => Some("cosy"),
        _ => None,
    }
    .map(text);
    let accent = name("accentColor").map(|c| text(&c.to_lowercase()));
    let time = name("timeFormat").filter(|t| t == "12h" || t == "24h");
    let date = pref("dateFormat").and_then(|v| {
        let order = match v.as_str()? {
            "auto" => "auto",
            "dayFirst" => "dmy",
            "us" => "mdy",
            "iso" => "ymd",
            _ => return None,
        };
        Some(text(order))
    });
    // The slider and its switch. A slider nobody moved follows the
    // automatic mode, as the current client reads it.
    let position = number("voiceSensitivity", 0.0, 100.0);
    let auto = flag("autoInputSensitivity").or_else(|| {
        #[expect(clippy::float_cmp, reason = "a rounded slider position")]
        position.map(|p| SettingValue::Bool(p == 50.0))
    });
    let decibels = pref("voiceSensitivityScale").is_some_and(|v| v == "db");
    let sensitivity = position.map(|p| if decibels { p } else { decibel_slider(p) });
    let forum_layout = pref("forumLayout").and_then(|v| {
        let layout = match v.as_str()? {
            "grid" => registry::FORUM_CARDS,
            "list" => registry::FORUM_LIST,
            "split" => registry::FORUM_READER,
            "feed" => registry::FORUM_FEED,
            _ => return None,
        };
        Some(text(layout))
    });
    let candidates = [
        ("appearance.theme", theme.as_deref().map(text)),
        ("appearance.accent", accent),
        ("appearance.font_size", whole("fontSize", 12.0, 20.0)),
        (
            "appearance.zoom",
            // Anything that is not exactly a level reads as 100 there.
            pref("zoomLevel")
                .and_then(|v| v.as_i64())
                .map(SettingValue::Int),
        ),
        ("appearance.density", density),
        ("appearance.time_format", time.as_deref().map(text)),
        ("appearance.date_order", date),
        ("appearance.reduced_motion", flag("reducedMotion")),
        ("appearance.sync_os_motion", flag("syncOsMotion")),
        ("appearance.high_contrast", flag("highContrast")),
        ("appearance.large_font", flag("largeFont")),
        ("appearance.underline_links", flag("underlineLinks")),
        (
            "appearance.saturation",
            // A value outside 0 to 100 reads as the default there.
            pref("saturation")
                .and_then(|v| v.as_f64())
                .filter(|n| (0.0..=100.0).contains(n))
                .map(|n| int(n.round())),
        ),
        ("appearance.role_colors", flag("roleColors")),
        ("text_images.link_previews", flag("showLinkPreviews")),
        ("text_images.embeds", flag("showEmbeds")),
        ("text_images.inline_media", flag("inlineMedia")),
        ("text_images.animate_gifs", flag("animateGifs")),
        ("text_images.forum_layout", forum_layout),
        ("text_images.forum_guidelines", flag("forumGuidelinesOpen")),
        ("text_images.animate_emoji", flag("animateEmoji")),
        ("text_images.send_gifs_at_once", flag("sendGifsImmediately")),
        ("text_images.emoji_button", flag("composerShowEmoji")),
        ("text_images.sticker_button", flag("composerShowSticker")),
        ("text_images.gif_button", flag("composerShowGif")),
        ("text_images.poll_button", flag("composerShowPoll")),
        ("text_images.voice_button", flag("composerShowVoice")),
        ("voice.input_volume", whole("inputVolume", 0.0, 200.0)),
        ("voice.output_volume", whole("outputVolume", 0.0, 200.0)),
        ("voice.auto_sensitivity", auto),
        ("voice.sensitivity", sensitivity.map(int)),
        ("voice.echo_cancellation", flag("echoCancellation")),
        ("voice.noise_suppression", flag("noiseSuppression")),
        (
            "voice.enhanced_suppression",
            flag("enhancedNoiseSuppression"),
        ),
        ("voice.voice_buffer_ms", voice_buffer),
        ("voice.soft_speech", flag("softSpeech")),
        ("voice.auto_gain", flag("autoGainControl")),
        ("voice.input_mode", input_mode.map(text)),
        (
            "voice.push_to_talk_key",
            talk_key.map(|k| SettingValue::Int(i64::from(k.vk()))),
        ),
        (
            "voice.push_to_talk_release_ms",
            whole("pttReleaseDelayMs", 0.0, 2000.0),
        ),
        ("voice.mute_key", shortcut_key("globalMuteVk")),
        ("voice.deafen_key", shortcut_key("globalDeafenVk")),
        ("voice.self_muted", flag("localMuted")),
        ("voice.self_deafened", flag("localDeafened")),
        ("voice.muted_before_deafen", flag("mutedBeforeDeafen")),
        ("voice.auto_play_cameras", flag("autoPlayCameras")),
        ("voice.mirror_camera", flag("mirrorSelfCamera")),
        ("voice.remember_muted_streams", flag("rememberMutedStreams")),
        ("voice.call_people", flag("callShowNonVideo")),
        ("voice.call_self_camera", flag("callShowSelfCamera")),
        ("voice.call_strip", flag("callShowStrip")),
        ("voice.call_chat", flag("callChatOpen")),
        ("voice.call_chat_width", call_chat_width),
        ("voice.dm_call_height", dm_call_height),
        ("voice.camera_quality", word("streamQuality")),
        ("voice.share_mode", share.mode.map(|m| text(&m))),
        ("voice.share_quality", share.quality.map(|q| text(&q))),
        (
            "voice.share_fps",
            share.fps.map(|fps| text(&fps.to_string())),
        ),
        ("voice.video_format", word("videoCodec")),
        ("notifications.desktop", flag("desktopNotifications")),
        (
            "notifications.level",
            pref("notificationLevel").and_then(|v| v.as_str().map(text)),
        ),
        ("notifications.suppress_everyone", flag("suppressEveryone")),
        (
            "notifications.sound_volume",
            whole("appSoundsVolume", 0.0, 100.0),
        ),
        (
            "notifications.sound_style",
            pref("soundStyle").and_then(|v| v.as_str().map(text)),
        ),
        ("notifications.flash_taskbar", flag("flashTaskbar")),
        ("notifications.unread_badge", flag("unreadBadge")),
        (
            "logs.min_level",
            name("logs_min_level").as_deref().map(text),
        ),
        ("logs.show", name("logs_filter_level").as_deref().map(text)),
        ("logs.events", flag("diagnosticEventLog")),
        ("app.developer_mode", flag("developerMode")),
        ("app.streamer_mode", flag("streamerMode")),
        ("app.streamer_on_share", flag("streamerModeAutoShare")),
        ("app.streamer_on_obs", flag("streamerModeAutoObs")),
        ("app.share_game", flag("shareGameActivity")),
        ("app.share_music", flag("shareMusicActivity")),
    ];
    let picked = keys::map(pref("keybinds"));
    let groups = SoundGroup::ALL.map(|g| (g.key(), flag(g.in_current_client())));
    let sounds = SoundSwitch::ALL.map(|s| (s.key(), flag(s.in_current_client())));
    let shares = share::SWITCHES.map(|(ours, theirs)| (ours, flag(theirs)));
    let picked = picked.into_iter().map(|(key, value)| (key, Some(value)));
    (candidates
        .into_iter()
        .chain(shares)
        .chain(picked)
        .chain(groups)
        .chain(sounds))
    .filter_map(|(key, value)| {
        let def = registry::find(key)?;
        Some((def.key, def.check(value?)?))
    })
    .collect()
}

/// A sensitivity from before the current client's slider was linear in
/// decibels, as the position that opens the microphone at the same level
/// (its `gateScale.ts`); 100 stays "no gate".
fn decibel_slider(position: f64) -> f64 {
    if position >= 100.0 {
        return 100.0;
    }
    let level_db = 20.0 * ((100.0 - position) / 100.0 * 0.1).log10();
    ((-10.0 - level_db) / 60.0 * 100.0).clamp(0.0, 99.0).round()
}

/// The JSON object in `path`; a missing file is an empty object.
fn read_map(path: &Path) -> Result<Map<String, Value>, ImportIssue> {
    let bytes = match read_capped(path, MAX_DOCUMENT_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(Map::new()),
        Err(e) => {
            tracing::warn!(error = %e, "a current-client file could not be read");
            return Err(ImportIssue::Unreadable);
        }
    };
    owncord_parse::store::parse_map(&bytes).map_err(|why| {
        tracing::warn!(%why, "a current-client file does not parse");
        ImportIssue::Unreadable
    })
}

/// The saved servers in the `owncord:profiles` envelope, and how many
/// entries were left out.
fn read_servers(envelope: Option<&Value>) -> Result<(Vec<SavedServer>, usize), ImportIssue> {
    let Some(envelope) = envelope.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), 0));
    };
    let schema = envelope.get("schemaVersion").and_then(Value::as_u64);
    let entries = envelope.get("profiles").and_then(Value::as_array);
    let (Some(schema), Some(entries)) = (schema, entries) else {
        return Err(ImportIssue::Unreadable);
    };
    if schema > PROFILES_SCHEMA {
        return Err(ImportIssue::Newer);
    }
    if schema < PROFILES_SCHEMA {
        return Err(ImportIssue::Unreadable);
    }
    let mut servers: Vec<SavedServer> = Vec::new();
    let mut dropped = 0;
    for entry in entries {
        match server_entry(entry) {
            Some(s) if !servers.iter().any(|e| e.key == s.key) => servers.push(s),
            _ => dropped += 1,
        }
    }
    Ok((servers, dropped))
}

/// One saved server of the current client. Its remembered-password and
/// auto-connect switches stay behind with the password itself.
fn server_entry(entry: &Value) -> Option<SavedServer> {
    let text = |k: &str| entry.get(k).and_then(Value::as_str).map(str::trim);
    let name = text("name").filter(|n| !n.is_empty())?;
    let host = text("host").filter(|h| !h.is_empty())?;
    let username = match entry.get("username") {
        None | Some(Value::Null) => "",
        Some(Value::String(u)) => u.trim(),
        Some(_) => return None,
    };
    let last_connected = text("lastConnected")
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map(jiff::Timestamp::as_second);
    let (key, address) = server_key(host)?;
    Some(SavedServer {
        key,
        address,
        name: name.to_owned(),
        username: username.to_owned(),
        last_connected,
        accounts: Vec::new(),
        remembered: None,
        session_only: false,
        auto_login: false,
        external_content: None,
        own_name: String::new(),
        icon: None,
        epoch: None,
    })
}

/// Our server key for an address the current client saved, and the
/// address in the form that parsed. A bare IPv6 literal, which that client
/// accepts, is saved bracketed so the connect form parses it too.
fn server_key(host: &str) -> Option<(String, String)> {
    let parse = |a: String| {
        ServerAddr::parse(&a, AddrPolicy::default())
            .ok()
            .map(|addr| (addr.key().as_str().to_owned(), a))
    };
    let key = parse(host.to_owned()).or_else(|| {
        let bare_v6 = host.matches(':').count() >= 2 && !host.contains(['[', '/']);
        bare_v6.then(|| parse(format!("[{host}]"))).flatten()
    })?;
    (key.0.len() <= MAX_PIN_KEY_BYTES).then_some(key)
}

/// Pins under our keys. The current client trusts only the entry stored
/// under its canonical key (`cert_store_key`); entries under other
/// spellings are leftovers it no longer reads, and stay behind.
fn cert_map(map: &Map<String, Value>) -> (BTreeMap<String, String>, usize) {
    let mut pins = BTreeMap::new();
    let mut dropped = 0;
    for (host, value) in map {
        let fp = value.as_str().map(str::to_ascii_lowercase);
        match fp {
            _ if cert_store_key(host) != *host => {}
            Some(fp)
                if !host.is_empty()
                    && host.len() <= MAX_PIN_KEY_BYTES
                    && is_valid_cert_fingerprint(&fp) =>
            {
                pins.insert(host.clone(), fp);
            }
            _ => dropped += 1,
        }
    }
    (pins, dropped)
}

/// One peer's pin text under its canonical key, then under each other
/// spelling (stored key, text).
type PeerSlots<'a> = (Option<&'a str>, Vec<(&'a str, &'a str)>);

/// Peer pins under our keys, `{server key}:{user id}`. The current client
/// may hold one peer under several host spellings; it reads them as one
/// union (canonical spelling first, then the others in key order), and so
/// does this.
fn peer_map(map: &Map<String, Value>) -> (BTreeMap<String, String>, usize) {
    let mut slots: BTreeMap<String, PeerSlots<'_>> = BTreeMap::new();
    let mut dropped = 0;
    for (stored, value) in map {
        let parts = stored.rsplit_once(':').filter(|(host, user)| {
            !host.is_empty() && !user.is_empty() && user.parse::<u64>().is_ok_and(|u| u > 0)
        });
        let (Some((host, user)), Some(text)) = (parts, value.as_str()) else {
            dropped += 1;
            continue;
        };
        let key = identity_pin_key(host, user);
        if key.len() > MAX_IDENTITY_PIN_KEY_BYTES {
            dropped += 1;
            continue;
        }
        let entry = slots.entry(key.clone()).or_default();
        if *stored == key {
            entry.0 = Some(text);
        } else {
            entry.1.push((stored.as_str(), text));
        }
    }
    let pins = slots
        .into_iter()
        .filter_map(|(key, (canonical, mut others))| {
            // Map order depends on serde_json features; the current client
            // reads the other spellings in key order.
            others.sort_unstable_by(|a, b| a.0.cmp(b.0));
            let others = others.into_iter().map(|(_, text)| text);
            let merged = merge_identity_pin_slots(canonical.into_iter().chain(others));
            match merged {
                Some(text) if !text.is_empty() => Some((key, text)),
                _ => {
                    dropped += 1;
                    None
                }
            }
        })
        .collect();
    (pins, dropped)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use owncord_persist::DocFile;

    use super::*;
    use crate::persistence::PersistRoot;
    use owncord_transport::fingerprint_hex;

    /// A scratch folder under the OS temp directory, removed on drop
    /// (`tempfile` is owncord-persist's alone, check-deps).
    pub(super) struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("oc-import-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub(super) fn path(&self) -> &Path {
            &self.0
        }

        pub(super) fn write(&self, name: &str, body: &str) {
            std::fs::write(self.0.join(name), body).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fp(seed: &str) -> String {
        fingerprint_hex(seed.as_bytes())
    }

    /// A current-client folder: two good servers, one bad, one repeat.
    pub(super) fn old_client(name: &str) -> Scratch {
        let dir = Scratch::new(name);
        let settings = serde_json::json!({
            "windowState": {"x": 1},
            PROFILES_KEY: {
                "schemaVersion": 1,
                "profiles": [
                    {"id": "1", "name": "Home", "host": "Chat.Example.org:443", "username": "alice",
                     "autoConnect": true, "rememberPassword": true, "color": "#fff",
                     "lastConnected": "2026-12-01T10:00:00.000Z"},
                    {"id": "2", "name": "Lan", "host": "fd00::7", "username": "bob",
                     "autoConnect": false, "color": "#000", "lastConnected": null},
                    {"id": "3", "name": "", "host": "nameless.example.org", "username": "x",
                     "autoConnect": false, "color": "#000", "lastConnected": null},
                    {"id": "4", "name": "Again", "host": "chat.example.org", "username": "c",
                     "autoConnect": false, "color": "#000", "lastConnected": null}
                ]
            }
        });
        dir.write(SETTINGS_FILE, &settings.to_string());
        let certs = serde_json::json!({
            "chat.example.org": fp("chat"),
            "CHAT.example.org:443": fp("chat").to_ascii_uppercase(),
            "split.example.org": fp("one"),
            "Split.example.org": fp("two"),
            "bad.example.org": "not a fingerprint",
        });
        dir.write(CERTS_FILE, &certs.to_string());
        let records = serde_json::json!({
            "chat.example.org": fp("chat"),
            "other.example.org": fp("other"),
        });
        dir.write(CERT_WEB_PKI_FILE, &records.to_string());
        let peers = serde_json::json!({
            "chat.example.org:42": "KA==",
            "Chat.Example.org:443:42": "KB==",
            "chat.example.org:7": "KC==",
            "CHAT.example.org:7": "KE==",
            "Chat.example.org:7": "KF==",
            "chat.example.org:nope": "KD==",
        });
        dir.write(IDENTITY_PINS_FILE, &peers.to_string());
        dir
    }

    #[test]
    fn reads_servers_pins_and_peer_pins_under_our_keys() {
        let dir = old_client("read");
        let found = ImportSource::at(dir.path().to_owned()).read();
        assert!(found.issues.is_empty(), "{:?}", found.issues);

        let keys: Vec<_> = found.servers.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys.len(), 2, "{keys:?}");
        assert_eq!(keys[0], "chat.example.org");
        let home = &found.servers[0];
        assert_eq!(home.name, "Home");
        assert_eq!(home.address, "Chat.Example.org:443");
        assert_eq!(home.username, "alice");
        assert_eq!(home.last_connected, Some(1_796_119_200));
        assert!(home.remembered.is_none() && !home.auto_login);
        assert_eq!(found.servers[1].name, "Lan");
        assert_eq!(found.servers[1].address, "[fd00::7]");
        for s in &found.servers {
            let addr = ServerAddr::parse(&s.address, AddrPolicy::default()).unwrap();
            assert_eq!(addr.key().as_str(), s.key);
        }

        // Only canonical keys: other spellings are leftovers the current
        // client no longer reads.
        assert_eq!(
            found.cert_pins.certs,
            BTreeMap::from([
                ("chat.example.org".to_owned(), fp("chat")),
                ("split.example.org".to_owned(), fp("one")),
            ])
        );
        assert_eq!(
            found.cert_pins.web_pki,
            BTreeMap::from([("chat.example.org".to_owned(), fp("chat"))])
        );

        assert_eq!(
            found
                .peer_pins
                .get("chat.example.org:42")
                .map(String::as_str),
            Some("KA==_KB==")
        );
        assert_eq!(
            found
                .peer_pins
                .get("chat.example.org:7")
                .map(String::as_str),
            Some("KC==_KE==_KF==")
        );
        assert_eq!(found.peer_pins.len(), 2);
        // Nameless and repeated servers, the bad pin and the non-numeric
        // peer.
        assert_eq!(found.dropped, 4);
    }

    #[test]
    fn a_missing_folder_or_file_is_nothing_to_import() {
        let dir = Scratch::new("empty");
        let found = ImportSource::at(dir.path().join("absent")).read();
        assert!(found.is_empty());
        assert!(found.issues.is_empty());
        dir.write(SETTINGS_FILE, r#"{"windowState":{}}"#);
        let found = ImportSource::at(dir.path().to_owned()).read();
        assert!(found.is_empty() && found.issues.is_empty());
    }

    #[test]
    fn a_bad_or_newer_file_skips_only_its_part() {
        let dir = old_client("bad");
        dir.write(CERTS_FILE, "{torn");
        let settings = serde_json::json!({PROFILES_KEY: {"schemaVersion": 2, "profiles": []}});
        dir.write(SETTINGS_FILE, &settings.to_string());
        let found = ImportSource::at(dir.path().to_owned()).read();
        assert_eq!(
            found.issues,
            vec![
                (ImportPart::Servers, ImportIssue::Newer),
                (ImportPart::CertPins, ImportIssue::Unreadable),
            ]
        );
        assert!(found.servers.is_empty());
        assert!(found.cert_pins.certs.is_empty() && found.cert_pins.web_pki.is_empty());
        assert_eq!(found.peer_pins.len(), 2);
        assert_eq!(
            std::fs::read(dir.path().join(CERTS_FILE)).unwrap(),
            b"{torn"
        );
    }

    /// Edge case 1: the import and the user's own changes race on the same
    /// stores. Both land, nothing already here is replaced, and the result
    /// reaches disk through the app's writer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn import_racing_the_apps_own_changes_loses_nothing() {
        let old = old_client("race-old");
        let ours = Scratch::new("race-ours");
        let root = PersistRoot::At(ours.path().to_owned());
        let p = Persistence::open(&root);
        p.profiles.add("Mine", "chat.example.org").unwrap();

        let mut found = ImportSource::at(old.path().to_owned()).read();
        for i in 0..20 {
            found.servers.push(SavedServer {
                key: format!("old{i}.example.org"),
                address: format!("old{i}.example.org"),
                name: format!("Old {i}"),
                ..found.servers[0].clone()
            });
        }
        let profiles = Arc::clone(&p.profiles);
        let by_hand = std::thread::spawn(move || {
            for i in 0..20 {
                profiles
                    .add(&format!("New {i}"), &format!("new{i}.example.org"))
                    .unwrap();
            }
        });
        let report = apply(&found, &p);
        by_hand.join().unwrap();

        assert_eq!(report.servers.added, 21, "Lan plus 20");
        assert_eq!(report.servers.kept, 1, "Home is already here as Mine");
        assert_eq!(report.cert_pins.added, 2);
        assert_eq!(report.peer_pins.added, 2);
        assert!(report.issues.is_empty());
        let list = p.profiles.list();
        assert_eq!(list.len(), 42);
        assert_eq!(list[0].name, "Mine");
        p.stop().await;

        let again = Persistence::open(&root);
        assert_eq!(again.profiles.list().len(), 42);
        assert_eq!(
            again.pins.snapshot().certs.get("chat.example.org"),
            Some(&fp("chat"))
        );
        assert!(matches!(
            again
                .peer_pins
                .book("chat.example.org")
                .read(owncord_proto::UserId::new(42).unwrap()),
            owncord_voice_api::PinRead::Pinned(p) if &*p == "KA==_KB=="
        ));
        again.stop().await;
    }

    /// Unsent text waits in the current client for the first sign-in to its
    /// server, also over a restart, and comes once. A server that was here
    /// already gets none: it has text of its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn unsent_text_waits_for_the_first_sign_in_to_an_added_server() {
        let ours = Scratch::new("drafts-ours");
        let root = PersistRoot::At(ours.path().to_owned());
        let draft = r#"{"5":{"content":"see you","savedAt":1}}"#.to_owned();
        let host = |h: &str| format!("owncord:drafts:{h}:7");
        let prefs = ["new", "here", "gone"]
            .map(|h| (host(&format!("{h}.example.org")), draft.clone()))
            .into();
        let mut found = Found {
            servers: ["new", "here", "gone"]
                .map(|n| serde_json::json!({"name": n, "host": format!("{n}.example.org")}))
                .map(|entry| server_entry(&entry).unwrap())
                .into(),
            drafts: drafts::read(&prefs, jiff::Timestamp::UNIX_EPOCH),
            ..Found::default()
        };
        let consent = serde_json::json!({
            "New.example.org:443": "auto", "here.example.org": "auto", "gone.example.org": 1,
        });
        consent::put_on(&mut found.servers, Some(&consent));
        let me = owncord_proto::UserId::new(7).unwrap();

        let p = Persistence::open(&root);
        p.profiles.add("Here", "here.example.org").unwrap();
        assert_eq!(apply(&found, &p).servers.added, 2);
        let choice = |key: &str| p.profiles.external_content(key);
        assert_eq!(
            choice("new.example.org"),
            Some(crate::profiles::ExternalChoice::Auto)
        );
        assert_eq!(choice("here.example.org"), None, "what is here stays");
        assert_eq!(choice("gone.example.org"), None);
        let target = ImportTarget::new(&p);
        let take = |t: &ImportTarget, f: Option<&Found>, key| t.take_drafts(f, key, me).len();
        assert_eq!(take(&target, Some(&found), "here.example.org"), 0);
        assert_eq!(take(&target, None, "new.example.org"), 0, "not read yet");
        target.forget_drafts("gone.example.org");
        p.stop().await;

        let again = Persistence::open(&root);
        let target = ImportTarget::new(&again);
        assert!(target.answered());
        assert_eq!(take(&target, Some(&found), "gone.example.org"), 0);
        assert_eq!(take(&target, Some(&found), "new.example.org"), 1);
        assert_eq!(take(&target, Some(&found), "new.example.org"), 0, "once");
        again.stop().await;
    }

    /// Edge case 2: this app's own pin file is unreadable this run. The
    /// pins are not imported (they would be lost at quit) and the file is
    /// left as it is; servers still come over.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unreadable_own_pin_file_takes_no_pins() {
        let old = old_client("blocked-old");
        let ours = Scratch::new("blocked-ours");
        let data = ours.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("pins.json"), b"{torn").unwrap();
        let p = Persistence::open(&PersistRoot::At(ours.path().to_owned()));
        assert!(p.pins_blocked());

        let found = ImportSource::at(old.path().to_owned()).read();
        let report = apply(&found, &p);
        assert_eq!(
            report.issues,
            vec![(ImportPart::CertPins, ImportIssue::NotSaved)]
        );
        assert_eq!(report.cert_pins, PinImport::default());
        assert_eq!(report.servers.added, 2);
        p.stop().await;
        assert_eq!(std::fs::read(data.join("pins.json")).unwrap(), b"{torn");
    }
    /// Our data folder can't be used: nothing is imported, since none of it
    /// would be kept, and the offer stays.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unusable_own_folder_takes_nothing() {
        let old = old_client("folder-old");
        let ours = Scratch::new("folder-ours");
        std::fs::write(ours.path().join("data"), b"not a folder").unwrap();
        let p = Persistence::open(&PersistRoot::At(ours.path().to_owned()));

        let found = ImportSource::at(old.path().to_owned()).read();
        let report = apply(&found, &p);
        assert_eq!(report.servers.added, 0);
        assert_eq!(report.cert_pins, PinImport::default());
        assert!(p.profiles.list().is_empty());
        assert!(!ImportTarget::new(&p).answered());
        p.stop().await;
    }

    /// A pin file from a newer build is read but never saved this run, so
    /// it takes no pins either.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_newer_own_pin_file_takes_no_pins() {
        let old = old_client("newer-old");
        let ours = Scratch::new("newer-ours");
        let data = ours.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let body = br#"{"version":99,"certs":{},"web_pki":{}}"#;
        std::fs::write(data.join("pins.json"), body).unwrap();
        let p = Persistence::open(&PersistRoot::At(ours.path().to_owned()));
        let report = apply(&ImportSource::at(old.path().to_owned()).read(), &p);
        assert_eq!(
            report.issues,
            vec![(ImportPart::CertPins, ImportIssue::NotSaved)]
        );
        p.stop().await;
        assert_eq!(std::fs::read(data.join("pins.json")).unwrap(), body);
    }
    /// Our own notification choices are from a newer build: none are taken
    /// over (they would be lost at quit), and the report says so.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_newer_own_choices_file_takes_no_choices() {
        let ours = Scratch::new("choices-ours");
        let root = PersistRoot::At(ours.path().to_owned());
        let prefs = BTreeMap::from([("mutedChannels:chat.example".into(), serde_json::json!([3]))]);
        let found = Found {
            notify: notify_choices::from_current_client(&prefs, |h| Some(h.to_owned()), 0),
            ..Found::default()
        };
        let p = Persistence::open(&root);
        assert_eq!(apply(&found, &p).settings, 1);
        p.stop().await;

        let file = owncord_persist::AppPaths::from_root(ours.path()).notifications_file();
        std::fs::write(&file, br#"{"version":99,"servers":{}}"#).unwrap();
        let p = Persistence::open(&root);
        let report = apply(&found, &p);
        assert_eq!(report.settings, 0);
        assert_eq!(
            report.issues,
            vec![(ImportPart::Settings, ImportIssue::NotSaved)]
        );
        p.stop().await;
    }

    /// Own files that are not saved this run take nothing over, which the
    /// report says once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn themes_games_and_sites_that_would_not_be_kept_are_not_counted() {
        let ours = Scratch::new("small-ours");
        let paths = owncord_persist::AppPaths::from_root(ours.path());
        paths.ensure_dirs().unwrap();
        for file in [
            paths.themes_file(),
            paths.games_file(),
            paths.players_file(),
            paths.trusted_sites_file(),
        ] {
            std::fs::write(file, br#"{"version":99}"#).unwrap();
        }
        let p = Persistence::open(&PersistRoot::At(ours.path().to_owned()));
        let prefs = BTreeMap::from([
            (
                "gameActivityGames".into(),
                serde_json::json!({"hidden": ["Chess"]}),
            ),
            (
                "musicActivityPlayers".into(),
                serde_json::json!({"hidden": ["player"]}),
            ),
        ]);
        let theme = r##"[{"id": "one", "name": "Plum", "css": ":root { --accent: #e58fd0; }"}]"##;
        let themes = Found {
            themes: themes::from_current_client(Some(theme), None, "slate"),
            ..Found::default()
        };
        let games = Found {
            games: games::from_current_client(&prefs),
            ..Found::default()
        };
        let players = Found {
            players: players::from_current_client(&prefs),
            ..Found::default()
        };
        let sites = Found {
            trusted_sites: vec!["example.org".into()],
            ..Found::default()
        };
        for (what, found) in [
            ("themes", themes),
            ("games", games),
            ("players", players),
            ("sites", sites),
        ] {
            assert!(!found.is_empty(), "{what}");
            let report = apply(&found, &p);
            assert_eq!(report.settings, 0, "{what}");
            let not_saved = (ImportPart::Settings, ImportIssue::NotSaved);
            assert_eq!(report.issues, vec![not_saved], "{what}");
        }
        assert!(p.themes.list().is_empty());
        assert!(!p.trusted_sites.trusts("example.org"));
        p.stop().await;
    }

    /// Edge case: a volumes file from a newer version takes nothing over and
    /// stays as it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn imported_volumes_are_saved_unless_the_file_is_newer() {
        let ours = Scratch::new("volumes-ours");
        let root = PersistRoot::At(ours.path().to_owned());
        let prefs = BTreeMap::from([("userVolume_7:chat.example".into(), serde_json::json!(40))]);
        let found = Found {
            volumes: peer_volumes::from_current_client(&prefs, |h| Some(h.to_owned())),
            ..Found::default()
        };
        assert!(!found.is_empty());
        let p = Persistence::open(&root);
        assert_eq!(apply(&found, &p).settings, 1);
        p.stop().await;
        let file = owncord_persist::AppPaths::from_root(ours.path()).peer_volumes_file();
        assert_eq!(
            DocFile::<PeerVolumeFile>::load(&file).unwrap().value,
            found.volumes
        );

        let newer = r#"{"version":99,"servers":{}}"#;
        std::fs::write(&file, newer).unwrap();
        let p = Persistence::open(&root);
        let report = apply(&found, &p);
        assert_eq!(report.settings, 0);
        assert_eq!(
            report.issues,
            vec![(ImportPart::Settings, ImportIssue::NotSaved)]
        );
        p.stop().await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
    }

    /// The answer is kept across runs, so the first-run offer shows once:
    /// an import counts, and so does Not now.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_answer_is_saved_and_shown_once() {
        let old = old_client("answer-old");
        let ours = Scratch::new("answer-ours");
        let root = PersistRoot::At(ours.path().to_owned());
        let p = Persistence::open(&root);
        let target = ImportTarget::new(&p);
        assert!(!target.answered());
        let report = target.apply(&ImportSource::at(old.path().to_owned()).read());
        assert_eq!(report.servers.added_keys.len(), 2);
        assert!(target.answered());
        p.stop().await;

        let again = Persistence::open(&root);
        assert!(ImportTarget::new(&again).answered());
        again.stop().await;

        let fresh = Scratch::new("answer-decline");
        let root = PersistRoot::At(fresh.path().to_owned());
        let p = Persistence::open(&root);
        ImportTarget::new(&p).decline();
        p.stop().await;
        let again = Persistence::open(&root);
        assert!(again.import_state.answered());
        assert!(again.profiles.list().is_empty());
        again.stop().await;
    }
    /// The user's own themes come along once, and the one in use goes on
    /// unless they picked a theme here.
    #[test]
    fn own_themes_come_along() {
        let list = serde_json::json!([
            {"id": "one", "name": "Plum", "css": ":root { --accent: #e58fd0; }"},
            {"id": "two", "name": "Shapes", "css": ".chat { border-radius: 0; }"},
            {"id": "one", "name": "Twice", "css": ":root { --accent: #000000; }"},
            {"id": "../up", "name": "Path", "css": ":root { --accent: #000000; }"},
            {"id": "three", "name": " ", "css": ":root { --accent: #000000; }"},
            7,
        ]);
        let read = |active| themes::from_current_client(Some(&list.to_string()), active, "slate");
        let themes = read(Some("one"));
        let [plum] = themes.themes.as_slice() else {
            panic!("{themes:?}");
        };
        assert_eq!((&*plum.name, &*plum.base), ("Plum", "slate"));
        assert_eq!(plum.colors["accent"], "#e58fd0");
        assert_eq!(themes.active.as_deref(), Some("one"));
        assert_eq!(read(Some("two")).active, None, "left out");
        assert!(
            themes::from_current_client(Some("{"), None, "slate")
                .themes
                .is_empty()
        );

        let found = Found {
            themes,
            ..Found::default()
        };
        assert!(!found.is_empty());
        for chosen in [false, true] {
            let settings = Arc::new(SettingsStore::default());
            if chosen {
                settings
                    .set(registry::THEME, SettingValue::Text("midnight".into()))
                    .unwrap();
            }
            let p = Persistence::in_memory();
            let target = ImportTarget::new(&p).with_settings(settings);
            assert_eq!(target.apply(&found).settings, 1);
            assert_eq!(p.themes.active().is_some(), !chosen);
            assert_eq!(target.apply(&found).settings, 0, "once");
            assert_eq!(p.themes.list().len(), 1);
        }
    }

    /// Servers that could not be kept leave the import unanswered.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unsaved_server_list_leaves_the_offer_open() {
        let old = old_client("unsaved-old");
        let ours = Scratch::new("unsaved-ours");
        let config = ours.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("profiles.json"), b"{torn").unwrap();
        let p = Persistence::open(&PersistRoot::At(ours.path().to_owned()));
        let target = ImportTarget::new(&p);
        let report = target.apply(&ImportSource::at(old.path().to_owned()).read());
        assert!(
            report
                .issues
                .contains(&(ImportPart::Servers, ImportIssue::NotSaved))
        );
        assert!(!target.answered());
        p.stop().await;
    }
    /// Copies the Chromium store written by Chromium itself (theme
    /// midnight, font size 18, compact, 24h, day first, sounds off, output
    /// 150) to where WebView2 keeps it under `dir`.
    fn webview2_store(dir: &Path) {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../owncord-persist/tests/fixtures/chromium-local-storage");
        let to = dir.join("EBWebView/Default/Local Storage/leveldb");
        std::fs::create_dir_all(&to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }

    /// Preferences come over where the user has not set them here; one
    /// they already set stays.
    #[test]
    fn preferences_fill_only_unset_settings() {
        let old = old_client("prefs-old");
        webview2_store(old.path());
        let found = ImportSource::at(old.path().to_owned()).read();
        assert!(found.issues.is_empty(), "{:?}", found.issues);
        let p = Persistence::in_memory();
        let settings = Arc::new(SettingsStore::new());
        settings
            .set("appearance.font_size", SettingValue::Int(14))
            .unwrap();
        let report = ImportTarget::new(&p)
            .with_settings(Arc::clone(&settings))
            .apply(&found);
        assert_eq!(report.settings, 7);
        let text = |k: &str| settings.get(k).and_then(|v| v.as_text().map(str::to_owned));
        assert_eq!(text("appearance.theme").as_deref(), Some("midnight"));
        assert_eq!(text("appearance.density").as_deref(), Some("compact"));
        assert_eq!(text("appearance.time_format").as_deref(), Some("24h"));
        assert_eq!(text("appearance.date_order").as_deref(), Some("dmy"));
        // A main switch comes over as one: the chimes under it keep theirs.
        let chimes = "notifications.sounds_messages";
        assert_eq!(settings.get(chimes), Some(SettingValue::Bool(false)));
        assert!(!settings.is_set("notifications.sound_message"));
        assert_eq!(
            settings.get("voice.output_volume"),
            Some(SettingValue::Int(150))
        );
        assert_eq!(
            settings.get("appearance.font_size"),
            Some(SettingValue::Int(14)),
            "the user's own choice stays"
        );
        assert_eq!(report.servers.added, 2, "the servers still come along");
    }

    /// A store that does not read is reported; servers and pins still
    /// import.
    #[test]
    fn an_unreadable_preference_store_leaves_the_rest() {
        let old = old_client("prefs-broken");
        let store = old.path().join("localstorage");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(store.join("tauri_localhost_0.localstorage"), b"not sqlite").unwrap();
        let found = ImportSource::at(old.path().to_owned()).read();
        assert_eq!(
            found.issues,
            vec![(ImportPart::Settings, ImportIssue::Unreadable)]
        );
        assert!(found.settings.is_empty());
        assert_eq!(found.servers.len(), 2);
        assert!(!found.cert_pins.certs.is_empty());
    }

    /// Close to tray and Start minimized are in the settings file, not with
    /// the preferences.
    #[test]
    fn the_window_choices_come_from_the_settings_file() {
        let dir = Scratch::new("window-choices");
        for (theirs, ours) in WINDOW_KEYS {
            for (value, expected) in [
                (serde_json::json!(true), Some(SettingValue::Bool(true))),
                (serde_json::json!("no"), None),
            ] {
                let settings = serde_json::json!({ theirs: value });
                dir.write(SETTINGS_FILE, &settings.to_string());
                let found = ImportSource::at(dir.path().to_path_buf()).read();
                let expected: Vec<_> = expected.map(|v| (ours, v)).into_iter().collect();
                assert_eq!(found.settings, expected);
            }
        }
    }

    /// Values are clamped like the current client clamps them; values our
    /// registry refuses and device ids are left out.
    #[test]
    fn preferences_out_of_range_are_left_out() {
        let prefs: BTreeMap<String, String> = [
            ("owncord:settings:fontSize", "16.6"),
            ("owncord:settings:largeFont", "true"),
            ("owncord:settings:saturation", "500"),
            ("owncord:settings:zoomLevel", "120"),
            ("owncord:settings:outputVolume", "1e999"),
            ("owncord:settings:theme", "\"bogus\""),
            ("owncord:settings:timeFormat", "\"auto\""),
            ("owncord:settings:inputVolume", "250"),
            ("owncord:settings:compactMode", "false"),
            ("owncord:settings:unreadBadge", "\"yes\""),
            ("owncord:settings:developerMode", "true"),
            ("owncord:settings:streamerModeAutoObs", "false"),
            ("owncord:settings:shareGameActivity", "false"),
            ("owncord:settings:shareMusicActivity", "false"),
            ("owncord:settings:showEmbeds", "false"),
            ("owncord:settings:inlineMedia", "1"),
            ("owncord:settings:composerShowPoll", "false"),
            ("owncord:settings:composerShowVoice", "false"),
            ("owncord:settings:audioInputDevice", "\"abc123\""),
            ("owncord:settings:pttVk", "5"),
            ("owncord:settings:pttReleaseDelayMs", "9000"),
            ("owncord:settings:globalMuteVk", "27"),
            ("owncord:settings:globalDeafenVk", "119"),
            (
                "owncord:settings:keybinds",
                r#"{"v":1,"bindings":{"disconnect":{"vk":76,"ctrl":true,"shift":true,"alt":false},"toggleStreamerMode":{"vk":72,"ctrl":true,"shift":true,"alt":false},"search":null,"emojiPicker":{"vk":49,"ctrl":true,"shift":true,"alt":false},"gifPicker":{"vk":71,"ctrl":true}}}"#,
            ),
            ("owncord:settings:streamQuality", "\"high\""),
            ("owncord:settings:videoCodec", "\"h265\""),
            ("owncord:settings:screenShareFps", "120"),
            ("owncord:settings:screenShareMode", "\"motion\""),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        assert_eq!(
            map_settings(&prefs),
            vec![
                ("appearance.font_size", SettingValue::Int(17)),
                ("appearance.density", SettingValue::Text(Arc::from("cosy"))),
                ("appearance.large_font", SettingValue::Bool(true)),
                ("text_images.embeds", SettingValue::Bool(false)),
                ("text_images.poll_button", SettingValue::Bool(false)),
                ("text_images.voice_button", SettingValue::Bool(false)),
                ("voice.input_volume", SettingValue::Int(200)),
                (
                    "voice.input_mode",
                    SettingValue::Text(Arc::from("push_to_talk"))
                ),
                ("voice.push_to_talk_key", SettingValue::Int(5)),
                ("voice.push_to_talk_release_ms", SettingValue::Int(2000)),
                ("voice.deafen_key", SettingValue::Int(119)),
                (
                    "voice.camera_quality",
                    SettingValue::Text(Arc::from("high"))
                ),
                ("voice.share_mode", SettingValue::Text(Arc::from("motion"))),
                (
                    "voice.share_quality",
                    SettingValue::Text(Arc::from("medium"))
                ),
                ("voice.share_fps", SettingValue::Text(Arc::from("60"))),
                ("app.developer_mode", SettingValue::Bool(true)),
                ("app.streamer_on_obs", SettingValue::Bool(false)),
                ("app.share_game", SettingValue::Bool(false)),
                ("app.share_music", SettingValue::Bool(false)),
                (
                    "voice.disconnect_key",
                    SettingValue::Int(0x1000 + 0x300 + 76)
                ),
                ("voice.streamer_key", SettingValue::Int(0x1000 + 0x300 + 72)),
                ("app.key_search", SettingValue::Int(0)),
            ]
        );
        let zoom = BTreeMap::from([(format!("{PREF}zoomLevel"), "125".to_owned())]);
        assert_eq!(
            map_settings(&zoom),
            vec![("appearance.zoom", SettingValue::Int(125))]
        );
    }

    /// Edge case: smooth motion without a saved rate shares at 60 there.
    #[test]
    fn smooth_motion_comes_with_its_own_size_and_rate() {
        let of = |prefs: &[(&str, &str)]| {
            let prefs = prefs.iter();
            let prefs = prefs.map(|(k, v)| (format!("{PREF}{k}"), (*v).to_owned()));
            let found = map_settings(&prefs.collect());
            let word = |key| {
                let value = found.iter().find(|(k, _)| *k == key)?.1.as_text()?;
                Some(value.to_owned())
            };
            (word("voice.share_quality"), word("voice.share_fps"))
        };
        let motion = ("screenShareMode", "\"motion\"");
        assert_eq!(of(&[motion]), (Some("medium".into()), Some("60".into())));
        let saved = [
            motion,
            ("screenShareQuality", "\"source\""),
            ("screenShareFps", "30"),
        ];
        assert_eq!(of(&saved), (Some("source".into()), Some("30".into())));
        assert_eq!(of(&[("screenShareMode", "\"detail\"")]), (None, None));
    }

    #[test]
    fn the_forum_choices_come_along() {
        for (theirs, ours) in [
            ("grid", Some(registry::FORUM_CARDS)),
            ("list", Some(registry::FORUM_LIST)),
            ("split", Some(registry::FORUM_READER)),
            ("feed", Some(registry::FORUM_FEED)),
            ("tiles", None),
        ] {
            let prefs = BTreeMap::from([
                (format!("{PREF}forumLayout"), format!("\"{theirs}\"")),
                (format!("{PREF}forumGuidelinesOpen"), "false".to_owned()),
            ]);
            let mut expected = Vec::new();
            if let Some(layout) = ours {
                expected.push((registry::FORUM_LAYOUT, SettingValue::Text(layout.into())));
            }
            expected.push((registry::FORUM_GUIDELINES, SettingValue::Bool(false)));
            assert_eq!(map_settings(&prefs), expected, "{theirs}");
        }
    }

    #[test]
    fn the_call_choices_come_along() {
        let names = [
            ("autoPlayCameras", "voice.auto_play_cameras"),
            ("mirrorSelfCamera", "voice.mirror_camera"),
            ("rememberMutedStreams", "voice.remember_muted_streams"),
            ("screenShareWindowsPicker", "voice.share_windows_picker"),
            ("callShowNonVideo", "voice.call_people"),
            ("callShowSelfCamera", "voice.call_self_camera"),
            ("callShowStrip", "voice.call_strip"),
            ("callChatOpen", "voice.call_chat"),
            ("softSpeech", "voice.soft_speech"),
        ];
        let prefs: BTreeMap<String, String> = names
            .iter()
            .map(|(name, _)| (format!("{PREF}{name}"), "false".to_owned()))
            .collect();
        let found = map_settings(&prefs);
        for (_, key) in names {
            assert!(found.contains(&(key, SettingValue::Bool(false))), "{key}");
        }
        assert_eq!(found.len(), names.len());
    }

    #[test]
    fn a_calls_sizes_come_along() {
        for (name, key, theirs, ours) in [
            ("dmCallHeight", registry::DM_CALL_HEIGHT, "311", 311),
            ("dmCallHeight", registry::DM_CALL_HEIGHT, "0", 0),
            ("dmCallHeight", registry::DM_CALL_HEIGHT, "90000", 2000),
            ("callChatWidth", registry::CALL_CHAT_WIDTH, "412", 412),
            ("callChatWidth", registry::CALL_CHAT_WIDTH, "90000", 640),
            ("sileroBufferMs", registry::VOICE_BUFFER_MS, "40", 40),
            ("sileroBufferMs", registry::VOICE_BUFFER_MS, "900", 300),
        ] {
            let prefs = BTreeMap::from([(format!("{PREF}{name}"), theirs.to_owned())]);
            assert_eq!(map_settings(&prefs), [(key, SettingValue::Int(ours))]);
        }
    }

    /// The density comes along as the current client drew it, and the
    /// accent in the spelling kept here.
    #[test]
    fn density_and_accent_come_along_as_they_were_drawn() {
        let mapped = |prefs: &[(&str, &str)]| -> Vec<(&'static str, String)> {
            let prefs: BTreeMap<String, String> = prefs
                .iter()
                .map(|(k, v)| (format!("{PREF}{k}"), (*v).to_owned()))
                .collect();
            map_settings(&prefs)
                .into_iter()
                .map(|(k, v)| (k, v.as_text().unwrap().to_owned()))
                .collect()
        };
        let density = |prefs: &[(&str, &str)]| {
            let found = mapped(prefs);
            found.into_iter().map(|(_, v)| v).next()
        };
        let deck = ("screenLayout", "\"deck\"");
        let log = ("chatDensity", "\"log\"");
        let cosy = ("chatDensity", "\"cosy\"");
        let compact = ("compactMode", "true");
        assert_eq!(density(&[deck]).as_deref(), Some("log"), "its default");
        assert_eq!(density(&[deck, log, compact]).as_deref(), Some("log"));
        assert_eq!(density(&[deck, cosy, compact]).as_deref(), Some("compact"));
        assert_eq!(density(&[deck, cosy]).as_deref(), Some("cosy"));
        assert_eq!(density(&[log]), None, "Classic never drew it");
        assert_eq!(density(&[log, compact]).as_deref(), Some("compact"));
        assert_eq!(
            mapped(&[("accentColor", "\"#FF7A45\"")]),
            vec![("appearance.accent", "#ff7a45".to_owned())]
        );
        assert!(mapped(&[("accentColor", "\"orange\"")]).is_empty());
    }

    /// The slider of a client from before the decibel scale keeps the level
    /// it opened at; a newer one keeps its position.
    #[test]
    fn the_sensitivity_slider_keeps_its_level_on_either_scale() {
        let read = |rest: &[(&str, &str)]| {
            let prefs: BTreeMap<String, String> = rest
                .iter()
                .map(|(k, v)| (format!("{PREF}{k}"), (*v).to_owned()))
                .collect();
            map_settings(&prefs)
        };
        let (auto, manual) = ("voice.auto_sensitivity", "voice.sensitivity");
        let old = [("voiceSensitivity", "90")];
        assert_eq!(
            read(&old),
            vec![
                (auto, SettingValue::Bool(false)),
                (manual, SettingValue::Int(50))
            ]
        );
        let new = [
            ("voiceSensitivity", "90"),
            ("voiceSensitivityScale", "\"db\""),
            ("autoInputSensitivity", "true"),
        ];
        assert_eq!(
            read(&new),
            vec![
                (auto, SettingValue::Bool(true)),
                (manual, SettingValue::Int(90))
            ]
        );
        assert!((decibel_slider(100.0) - 100.0).abs() < 0.1);
        assert!((decibel_slider(0.0) - 17.0).abs() < 0.1);
    }
}
