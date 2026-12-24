//! The devices the user picked: each is saved with its name, which is shown
//! while it is not connected.

use std::sync::Arc;

use owncord_voice_api::DeviceKind;

use super::registry::{self, SettingValue};
use super::store::{SettingError, SettingsStore};

/// Longest name kept, in characters: one a setting always takes.
const MAX_NAME_CHARS: usize = registry::MAX_DEVICE_ID_BYTES / 4;

/// The settings that hold the id and the name of the picked device.
fn keys(kind: DeviceKind) -> (&'static str, &'static str) {
    match kind {
        DeviceKind::AudioInput => (registry::INPUT_DEVICE, registry::INPUT_DEVICE_NAME),
        DeviceKind::AudioOutput => (registry::OUTPUT_DEVICE, registry::OUTPUT_DEVICE_NAME),
        DeviceKind::Camera => (registry::CAMERA_DEVICE, registry::CAMERA_DEVICE_NAME),
    }
}

impl SettingsStore {
    /// The id and the name of the device picked for `kind`; no id follows the
    /// OS default.
    #[must_use]
    pub fn device(&self, kind: DeviceKind) -> (String, String) {
        let (id, name) = keys(kind);
        (self.text(id), self.text(name))
    }

    /// Picks the device `id`, called `name`, for `kind` (both empty: the OS
    /// default). Returns whether anything changed.
    ///
    /// # Errors
    ///
    /// [`SettingError::Invalid`] for an id that is too long or holds control
    /// characters.
    pub fn pick_device(
        &self,
        kind: DeviceKind,
        id: &str,
        name: &str,
    ) -> Result<bool, SettingError> {
        let name: String = (name.chars().filter(|c| !c.is_control()))
            .take(MAX_NAME_CHARS)
            .collect();
        let (id_key, name_key) = keys(kind);
        self.set_many(&[
            (id_key, SettingValue::Text(Arc::from(id))),
            (name_key, SettingValue::Text(Arc::from(name))),
        ])
    }
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::DeviceId;

    use super::*;

    #[test]
    fn a_device_is_saved_with_a_name_that_fits() {
        let store = SettingsStore::new();
        let kind = DeviceKind::AudioInput;
        store.pick_device(kind, "mic-1", "Desk\nmic").unwrap();
        assert_eq!(store.device(kind), ("mic-1".into(), "Deskmic".into()));
        assert_eq!(store.voice().input.map(|d| d.0), Some("mic-1".into()));
        assert_eq!(store.device(DeviceKind::Camera), Default::default());

        let long = "\u{1F3A4}".repeat(300);
        store.pick_device(kind, "mic-2", &long).unwrap();
        assert_eq!(store.device(kind).1.chars().count(), MAX_NAME_CHARS);
        assert!(store.pick_device(kind, "a\nb", "x").is_err());
        store.pick_device(kind, "", "").unwrap();
        assert_eq!(store.device(kind), Default::default());
    }

    #[test]
    fn the_camera_that_is_kept_is_not_called_like_the_one_that_failed() {
        let (store, kind) = (SettingsStore::new(), DeviceKind::Camera);
        let id = |id: &str| DeviceId(Arc::from(id));
        store.pick_device(kind, "broken", "Broken camera").unwrap();
        store.camera_kept(Some(&id("other")), Some(id("desk")));
        assert_eq!(store.device(kind).0, "broken", "another was picked");
        store.camera_kept(Some(&id("broken")), Some(id("desk")));
        assert_eq!(store.device(kind), ("desk".into(), String::new()));
    }
}
