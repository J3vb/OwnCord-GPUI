//! The authoritative settings store, tokio side (section 10.6).
//!
//! Values are checked against the [`registry`](super::registry). One `watch`
//! per key group carries the group's effective values (the user's value, or
//! the default); typed views (voice devices, network) have their own
//! `watch` for the consumers that predate the registry.
//!
//! Saving: after every change the store hands its saved values to a
//! [`SettingsSink`] while it still holds its lock, so the sink sees changes
//! in order. A saved entry this build cannot read (a key from a newer build,
//! a hand-edited value out of range) is kept as it is and written back
//! untouched until the user changes that setting.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_persist::MAX_SETTINGS_ENTRIES;
use owncord_voice_api::{
    AudioProcessing, CameraQuality, DeviceId, DeviceKind, DeviceSelection, PeerVolume, Sensitivity,
    VideoFormat, VideoSettings,
};
use serde_json::{Map, Value};
use tokio::sync::watch;

use super::registry::{self, SettingDef, SettingGroup, SettingValue};

/// Why a change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SettingError {
    /// No such setting.
    #[error("unknown setting")]
    UnknownKey,
    /// The value is not valid for the setting.
    #[error("invalid setting value")]
    Invalid,
}

/// Receives the saved values after each change, with the store's lock held:
/// it must not block or call back into the store.
pub trait SettingsSink: Send + Sync {
    /// The values to save: every changed setting plus the kept entries.
    fn settings_changed(&self, saved: &Map<String, Value>);
}

/// A group's effective values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupValues(Arc<BTreeMap<&'static str, SettingValue>>);

impl GroupValues {
    /// The value of `key`, if it is in this group.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.0.get(key)
    }

    /// The bool of `key`; `false` if it is not a bool of this group.
    #[must_use]
    pub fn bool(&self, key: &str) -> bool {
        self.get(key)
            .and_then(SettingValue::as_bool)
            .unwrap_or(false)
    }

    /// The number of `key`; `0` if it is not a number of this group.
    #[must_use]
    pub fn int(&self, key: &str) -> i64 {
        self.get(key).and_then(SettingValue::as_int).unwrap_or(0)
    }

    /// The text of `key`; empty if it is not text of this group.
    #[must_use]
    pub fn text(&self, key: &str) -> &str {
        self.get(key).and_then(SettingValue::as_text).unwrap_or("")
    }
}

#[derive(Default)]
struct State {
    /// The user's values for known settings.
    saved: BTreeMap<&'static str, SettingValue>,
    /// Saved entries this build cannot read, written back untouched.
    kept: Map<String, Value>,
    sink: Option<Arc<dyn SettingsSink>>,
}

impl State {
    fn effective(&self, def: &SettingDef) -> SettingValue {
        self.saved
            .get(def.key)
            .cloned()
            .unwrap_or_else(|| def.default.clone())
    }

    fn group(&self, group: SettingGroup) -> GroupValues {
        GroupValues(Arc::new(
            registry::all()
                .iter()
                .filter(|d| d.group == group)
                .map(|d| (d.key, self.effective(d)))
                .collect(),
        ))
    }

    fn to_json(&self) -> Map<String, Value> {
        let mut out = self.kept.clone();
        out.extend(
            self.saved
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.to_json())),
        );
        out
    }
}

/// One `watch` per key group; consumers subscribe to their group.
pub struct SettingsStore {
    state: Mutex<State>,
    groups: [watch::Sender<GroupValues>; SettingGroup::ALL.len()],
    voice: watch::Sender<DeviceSelection>,
    processing: watch::Sender<AudioProcessing>,
    video: watch::Sender<VideoSettings>,
}

impl std::fmt::Debug for SettingsStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsStore").finish_non_exhaustive()
    }
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the pick for `kind` is saved: its id and its name.
fn device_keys(kind: DeviceKind) -> (&'static str, &'static str) {
    match kind {
        DeviceKind::AudioInput => (registry::INPUT_DEVICE, registry::INPUT_DEVICE_NAME),
        DeviceKind::AudioOutput => (registry::OUTPUT_DEVICE, registry::OUTPUT_DEVICE_NAME),
        DeviceKind::Camera => (registry::CAMERA_DEVICE, registry::CAMERA_DEVICE_NAME),
    }
}

fn device(group: &GroupValues, key: &str) -> Option<DeviceId> {
    let id = group.text(key);
    (!id.is_empty()).then(|| DeviceId(Arc::from(id)))
}

fn voice_view(group: &GroupValues) -> DeviceSelection {
    DeviceSelection {
        input: device(group, registry::INPUT_DEVICE),
        output: device(group, registry::OUTPUT_DEVICE),
        camera: device(group, registry::CAMERA_DEVICE),
    }
}

fn processing_view(group: &GroupValues) -> AudioProcessing {
    let volume = |key| PeerVolume::new(u16::try_from(group.int(key)).unwrap_or(100));
    AudioProcessing {
        echo_cancellation: group.bool(registry::ECHO_CANCELLATION),
        noise_suppression: group.bool(registry::NOISE_SUPPRESSION),
        enhanced_suppression: group.bool(registry::ENHANCED_SUPPRESSION),
        auto_gain: group.bool(registry::AUTO_GAIN),
        input_volume: volume(registry::INPUT_VOLUME),
        output_volume: volume(registry::OUTPUT_VOLUME),
        sensitivity: if group.bool(registry::AUTO_SENSITIVITY) {
            Sensitivity::Auto
        } else {
            Sensitivity::Manual(u8::try_from(group.int(registry::SENSITIVITY)).unwrap_or(50))
        },
    }
}

fn video_view(group: &GroupValues) -> VideoSettings {
    VideoSettings {
        camera: match group.text(registry::CAMERA_QUALITY) {
            "low" => CameraQuality::Low,
            "high" => CameraQuality::High,
            "source" => CameraQuality::Source,
            _ => CameraQuality::Medium,
        },
        format: match group.text(registry::VIDEO_FORMAT) {
            "vp8" => Some(VideoFormat::Vp8),
            "h264" => Some(VideoFormat::H264),
            "vp9" => Some(VideoFormat::Vp9),
            _ => None,
        },
    }
}

fn publish<T: PartialEq>(tx: &watch::Sender<T>, value: T) {
    tx.send_if_modified(|v| {
        let changed = *v != value;
        *v = value;
        changed
    });
}

impl SettingsStore {
    /// Defaults everywhere, saved nowhere.
    #[must_use]
    pub fn new() -> Self {
        let state = State::default();
        let groups = SettingGroup::ALL.map(|g| watch::Sender::new(state.group(g)));
        let voice = voice_view(&state.group(SettingGroup::Voice));
        let processing = processing_view(&state.group(SettingGroup::Voice));
        let video = video_view(&state.group(SettingGroup::Voice));
        Self {
            state: Mutex::new(state),
            groups,
            voice: watch::Sender::new(voice),
            processing: watch::Sender::new(processing),
            video: watch::Sender::new(video),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends every group's values; a group that did not change notifies
    /// nobody. Called with the lock held, so watchers see changes in order.
    fn publish_all(&self, state: &State) {
        for g in SettingGroup::ALL {
            let values = state.group(g);
            match g {
                SettingGroup::Voice => {
                    publish(&self.voice, voice_view(&values));
                    publish(&self.processing, processing_view(&values));
                    publish(&self.video, video_view(&values));
                }
                SettingGroup::Appearance
                | SettingGroup::TextImages
                | SettingGroup::Notifications
                | SettingGroup::Logs
                | SettingGroup::App => {}
            }
            publish(&self.groups[g.index()], values);
        }
    }

    /// Replaces every value with `saved` (the loaded `settings.json`
    /// scope) and saves later changes through `sink`. Entries that are not
    /// valid here are kept as they are. Returns how many were kept unread.
    pub fn load(&self, saved: &Map<String, Value>, sink: Option<Arc<dyn SettingsSink>>) -> usize {
        let mut state = self.lock();
        state.saved.clear();
        state.kept.clear();
        for (key, raw) in saved {
            match registry::find(key).and_then(|d| Some((d.key, d.from_json(raw)?))) {
                Some((key, value)) => {
                    state.saved.insert(key, value);
                }
                None => {
                    state.kept.insert(key.clone(), raw.clone());
                }
            }
        }
        state.sink = sink;
        self.publish_all(&state);
        state.kept.len()
    }

    /// The effective value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        let def = registry::find(key)?;
        Some(self.lock().effective(def))
    }

    /// The effective bool of `key`; `false` if it is not a bool setting.
    #[must_use]
    pub fn bool(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// The effective number of `key`; `0` if it is not a number setting.
    #[must_use]
    pub fn int(&self, key: &str) -> i64 {
        self.get(key).and_then(|v| v.as_int()).unwrap_or(0)
    }

    /// The effective text of `key`; empty if it is not a text setting.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        self.get(key)
            .and_then(|v| v.as_text().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Whether the user changed `key` (it is not following its default).
    #[must_use]
    pub fn is_set(&self, key: &str) -> bool {
        self.lock().saved.contains_key(key)
    }

    /// A group's effective values.
    #[must_use]
    pub fn group(&self, group: SettingGroup) -> GroupValues {
        self.groups[group.index()].borrow().clone()
    }

    /// Follows a group. Clone values out of `borrow()` and drop the guard
    /// before changing a setting: the store sends while it holds its lock.
    #[must_use]
    pub fn subscribe(&self, group: SettingGroup) -> watch::Receiver<GroupValues> {
        self.groups[group.index()].subscribe()
    }

    /// The saved values as `settings.json` holds them.
    #[must_use]
    pub fn saved(&self) -> Map<String, Value> {
        self.lock().to_json()
    }

    /// Sets one setting. Returns whether anything changed.
    ///
    /// # Errors
    ///
    /// [`SettingError`] for an unknown key or an invalid value; nothing
    /// changes then.
    pub fn set(&self, key: &str, value: SettingValue) -> Result<bool, SettingError> {
        self.set_many(&[(key, value)])
    }

    /// Sets several settings at once: all are checked first, then applied
    /// together, so watchers see one change. Returns whether anything
    /// changed.
    ///
    /// # Errors
    ///
    /// [`SettingError`] for any unknown key or invalid value; nothing
    /// changes then.
    pub fn set_many(&self, changes: &[(&str, SettingValue)]) -> Result<bool, SettingError> {
        let mut checked = Vec::with_capacity(changes.len());
        for (key, value) in changes {
            let def = registry::find(key).ok_or(SettingError::UnknownKey)?;
            let value = def.check(value.clone()).ok_or(SettingError::Invalid)?;
            checked.push((def.key, value));
        }
        let mut state = self.lock();
        let mut changed = false;
        for (key, value) in checked {
            changed |= state.kept.remove(key).is_some();
            changed |= state.saved.insert(key, value.clone()).as_ref() != Some(&value);
        }
        // A file at the entry cap stays loadable: an entry this build cannot
        // read makes room for the one the user just changed.
        while state.saved.len() + state.kept.len() > MAX_SETTINGS_ENTRIES {
            let Some(extra) = state.kept.keys().next().cloned() else {
                break;
            };
            state.kept.remove(&extra);
        }
        if changed {
            self.publish_all(&state);
            if let Some(sink) = &state.sink {
                sink.settings_changed(&state.to_json());
            }
        }
        Ok(changed)
    }

    /// Returns `key` to its default. Returns whether anything changed.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownKey`].
    pub fn reset(&self, key: &str) -> Result<bool, SettingError> {
        let def = registry::find(key).ok_or(SettingError::UnknownKey)?;
        let mut state = self.lock();
        let changed = state.saved.remove(def.key).is_some() | state.kept.remove(def.key).is_some();
        if changed {
            self.publish_all(&state);
            if let Some(sink) = &state.sink {
                sink.settings_changed(&state.to_json());
            }
        }
        Ok(changed)
    }

    /// Returns every setting but `keep` to its default, in one save. What a
    /// newer version saved stays.
    pub fn reset_all_but(&self, keep: &[&str]) {
        let mut state = self.lock();
        let mut changed = false;
        for def in registry::all().iter().filter(|d| !keep.contains(&d.key)) {
            changed |= state.saved.remove(def.key).is_some();
            changed |= state.kept.remove(def.key).is_some();
        }
        if changed {
            self.publish_all(&state);
            if let Some(sink) = &state.sink {
                sink.settings_changed(&state.to_json());
            }
        }
    }

    /// The voice device selection.
    #[must_use]
    pub fn voice(&self) -> DeviceSelection {
        self.voice.borrow().clone()
    }

    /// Follows the voice device selection (same rule as
    /// [`Self::subscribe`] for `borrow()`).
    #[must_use]
    pub fn subscribe_voice(&self) -> watch::Receiver<DeviceSelection> {
        self.voice.subscribe()
    }

    /// Follows how the microphone is processed and how loud calls play
    /// (same rule as [`Self::subscribe`] for `borrow()`).
    #[must_use]
    pub fn subscribe_processing(&self) -> watch::Receiver<AudioProcessing> {
        self.processing.subscribe()
    }

    /// Follows how this user's video is sent (same rule as
    /// [`Self::subscribe`] for `borrow()`).
    #[must_use]
    pub fn subscribe_video(&self) -> watch::Receiver<VideoSettings> {
        self.video.subscribe()
    }

    /// Replaces the voice device selection (`None` follows the OS default).
    ///
    /// # Errors
    ///
    /// [`SettingError::Invalid`] for a device id that is too long or holds
    /// control characters.
    pub fn set_voice(&self, value: &DeviceSelection) -> Result<bool, SettingError> {
        let id = |d: &Option<DeviceId>| {
            SettingValue::Text(
                d.as_ref()
                    .map_or_else(|| Arc::from(""), |d| Arc::clone(&d.0)),
            )
        };
        self.set_many(&[
            (registry::INPUT_DEVICE, id(&value.input)),
            (registry::OUTPUT_DEVICE, id(&value.output)),
            (registry::CAMERA_DEVICE, id(&value.camera)),
        ])
    }

    /// The id of the device picked for `kind` (empty: the system's own) and
    /// the name it had, as far as it is known.
    #[must_use]
    pub fn device(&self, kind: DeviceKind) -> (String, String) {
        let (id, name) = device_keys(kind);
        (self.text(id), self.text(name))
    }

    /// Picks the device `id` for `kind` (empty: the system's own) and keeps
    /// its `name`, which says which one it was while it is not connected.
    pub fn pick_device(&self, kind: DeviceKind, id: &str, name: &str) {
        let (id_key, name_key) = device_keys(kind);
        let text = |t: &str| SettingValue::Text(Arc::from(t));
        // A name the file does not take is left out; the pick still counts.
        // An id is at most 512 bytes and the OS gives shorter ones.
        let _ = self
            .set_many(&[(id_key, text(id)), (name_key, text(name))])
            .or_else(|_| self.set_many(&[(id_key, text(id)), (name_key, text(""))]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_persist::SettingsFile;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<Map<String, Value>>>);

    impl SettingsSink for Recorder {
        fn settings_changed(&self, saved: &Map<String, Value>) {
            self.0.lock().unwrap().push(saved.clone());
        }
    }

    fn json(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => panic!(),
        }
    }

    #[test]
    fn unchanged_values_do_not_notify() {
        let s = SettingsStore::new();
        let rx = s.subscribe(SettingGroup::App);
        let on = s.bool(registry::CLOSE_TO_TRAY);
        s.set(registry::CLOSE_TO_TRAY, SettingValue::Bool(on))
            .unwrap();
        assert!(!rx.has_changed().unwrap(), "the default again");
        s.set(registry::CLOSE_TO_TRAY, SettingValue::Bool(!on))
            .unwrap();
        assert!(rx.has_changed().unwrap());
    }

    #[test]
    fn a_pick_keeps_the_name_of_its_device() {
        let s = SettingsStore::new();
        let mic = DeviceKind::AudioInput;
        s.pick_device(mic, "wasapi:{0}", "Desk mic");
        assert_eq!(s.device(mic), ("wasapi:{0}".into(), "Desk mic".into()));
        // A name that cannot be saved does not stop the pick.
        s.pick_device(mic, "mic-2", "Bad\nname");
        assert_eq!(s.device(mic), ("mic-2".into(), String::new()));
        assert_eq!(s.device(DeviceKind::Camera), Default::default());
        s.pick_device(mic, "", "");
        assert_eq!(s.voice().input, None);
    }

    #[test]
    fn a_change_wakes_only_its_own_group_and_reaches_the_sink() {
        let s = SettingsStore::new();
        let sink = Arc::new(Recorder::default());
        assert_eq!(s.load(&Map::new(), Some(sink.clone())), 0);
        let mut appearance = s.subscribe(SettingGroup::Appearance);
        let mut voice = s.subscribe(SettingGroup::Voice);
        appearance.mark_unchanged();
        voice.mark_unchanged();
        assert_eq!(
            s.set(registry::THEME, SettingValue::Text(Arc::from("midnight"))),
            Ok(true)
        );
        assert!(appearance.has_changed().unwrap());
        assert!(!voice.has_changed().unwrap());
        assert_eq!(
            s.group(SettingGroup::Appearance).text(registry::THEME),
            "midnight"
        );
        assert_eq!(
            sink.0.lock().unwrap().last(),
            Some(&json(serde_json::json!({ "appearance.theme": "midnight" })))
        );
        // The same value again changes nothing and saves nothing.
        assert_eq!(
            s.set(registry::THEME, SettingValue::Text(Arc::from("midnight"))),
            Ok(false)
        );
        assert_eq!(sink.0.lock().unwrap().len(), 1);
        assert_eq!(s.reset(registry::THEME), Ok(true));
        assert_eq!(
            s.get(registry::THEME),
            Some(SettingValue::Text(Arc::from("gunmetal")))
        );
        assert_eq!(sink.0.lock().unwrap().last(), Some(&Map::new()));
    }

    #[test]
    fn an_invalid_change_changes_nothing() {
        let s = SettingsStore::new();
        assert_eq!(
            s.set("appearance.nope", SettingValue::Bool(true)),
            Err(SettingError::UnknownKey)
        );
        assert_eq!(
            s.set_many(&[
                (registry::FONT_SIZE, SettingValue::Int(18)),
                (registry::INPUT_VOLUME, SettingValue::Int(500)),
            ]),
            Err(SettingError::Invalid)
        );
        assert_eq!(s.get(registry::FONT_SIZE), Some(SettingValue::Int(16)));
        assert!(!s.is_set(registry::FONT_SIZE));
    }

    /// Edge case: a saved file with a hand-edited bad value and a key from
    /// a newer build. Both are written back untouched, the bad value acts
    /// as its default, and setting that key replaces it.
    #[test]
    fn unreadable_entries_are_kept_until_the_setting_changes() {
        let s = SettingsStore::new();
        let sink = Arc::new(Recorder::default());
        let file = json(serde_json::json!({
            "appearance.font_size": 99,
            "appearance.theme": "light",
            "later.thing": [1, 2],
        }));
        assert_eq!(s.load(&file, Some(sink.clone())), 2);
        assert_eq!(s.get(registry::FONT_SIZE), Some(SettingValue::Int(16)));
        assert_eq!(
            s.get(registry::THEME),
            Some(SettingValue::Text(Arc::from("light")))
        );
        assert_eq!(s.saved(), file);
        s.set(registry::DENSITY, SettingValue::Text(Arc::from("compact")))
            .unwrap();
        let saved = sink.0.lock().unwrap().last().cloned().unwrap();
        assert_eq!(saved.get("appearance.font_size"), Some(&Value::from(99)));
        assert_eq!(saved.get("later.thing"), Some(&serde_json::json!([1, 2])));
        s.set(registry::FONT_SIZE, SettingValue::Int(18)).unwrap();
        let saved = sink.0.lock().unwrap().last().cloned().unwrap();
        assert_eq!(saved.get("appearance.font_size"), Some(&Value::from(18)));
    }

    #[test]
    fn a_reset_keeps_the_named_settings_and_a_newer_versions() {
        let s = SettingsStore::new();
        let sink = Arc::new(Recorder::default());
        let file = json(serde_json::json!({
            "appearance.font_size": 99,
            "appearance.density": "compact",
            "appearance.theme": "light",
            "later.thing": 1,
        }));
        s.load(&file, Some(sink.clone()));
        s.reset_all_but(&[registry::THEME]);
        let left = json(serde_json::json!({ "appearance.theme": "light", "later.thing": 1 }));
        assert_eq!(s.saved(), left);
        s.reset_all_but(&[registry::THEME]);
        assert_eq!(*sink.0.lock().unwrap(), [left], "one save");
    }

    /// A file at the entry cap with entries this build cannot read: a
    /// change drops one of those, so the file written loads again.
    #[test]
    fn a_change_never_pushes_the_file_past_the_entry_cap() {
        let s = SettingsStore::new();
        let sink = Arc::new(Recorder::default());
        let file: Map<String, Value> = (0..MAX_SETTINGS_ENTRIES)
            .map(|i| (format!("later.k{i:04}"), Value::from(1)))
            .collect();
        assert_eq!(s.load(&file, Some(sink.clone())), MAX_SETTINGS_ENTRIES);
        s.set(registry::THEME, SettingValue::Text(Arc::from("light")))
            .unwrap();
        let saved = sink.0.lock().unwrap().last().cloned().unwrap();
        assert_eq!(saved.len(), MAX_SETTINGS_ENTRIES);
        assert_eq!(saved.get(registry::THEME), Some(&Value::from("light")));
        assert!(SettingsFile { global: saved }.within_bounds());
    }

    #[test]
    fn the_processing_view_starts_at_the_engines_defaults_and_follows_its_keys() {
        let s = SettingsStore::new();
        let mut rx = s.subscribe_processing();
        assert_eq!(*rx.borrow_and_update(), AudioProcessing::default());
        s.set(registry::SENSITIVITY, SettingValue::Int(70)).unwrap();
        assert!(!rx.has_changed().unwrap(), "automatic mode ignores it");
        s.set_many(&[
            (registry::AUTO_SENSITIVITY, SettingValue::Bool(false)),
            (registry::INPUT_VOLUME, SettingValue::Int(150)),
            (registry::ENHANCED_SUPPRESSION, SettingValue::Bool(true)),
        ])
        .unwrap();
        assert_eq!(
            *rx.borrow_and_update(),
            AudioProcessing {
                sensitivity: Sensitivity::Manual(70),
                input_volume: PeerVolume::new(150),
                enhanced_suppression: true,
                ..AudioProcessing::default()
            }
        );
        s.set(
            registry::INPUT_DEVICE,
            SettingValue::Text(Arc::from("mic-1")),
        )
        .unwrap();
        assert!(!rx.has_changed().unwrap(), "a device is not processing");
    }

    #[test]
    fn the_voice_view_follows_the_device_keys() {
        let s = SettingsStore::new();
        let mut rx = s.subscribe_voice();
        rx.mark_unchanged();
        let pick = DeviceSelection {
            input: Some(DeviceId(Arc::from("mic-1"))),
            output: None,
            camera: None,
        };
        assert_eq!(s.set_voice(&pick), Ok(true));
        assert!(rx.has_changed().unwrap());
        assert_eq!(s.voice(), pick);
        assert_eq!(
            s.get(registry::INPUT_DEVICE),
            Some(SettingValue::Text(Arc::from("mic-1")))
        );
        // Loading a file replaces the view too.
        s.load(
            &json(serde_json::json!({ "voice.output_device": "spk" })),
            None,
        );
        assert_eq!(s.voice().input, None);
        assert_eq!(s.voice().output, Some(DeviceId(Arc::from("spk"))));
    }
}
