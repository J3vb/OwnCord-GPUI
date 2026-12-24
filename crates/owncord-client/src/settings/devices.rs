//! The devices the user picked: each is saved with its name, which is shown
//! while it is not connected.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};

use owncord_voice_api::{DeviceId, DeviceKind};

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
        let before = self.device(kind);
        let changed = self.set_many(&[
            (id_key, SettingValue::Text(Arc::from(id))),
            (name_key, SettingValue::Text(Arc::from(name))),
        ])?;
        if kind == DeviceKind::Camera && before.0 != id {
            self.camera_names().insert(before.0, before.1);
        }
        Ok(changed)
    }

    fn camera_names(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        (self.cameras_before.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The camera `wanted` does not work and `kept` is still used: that is
    /// the chosen one again, with its own name, unless another was picked
    /// meanwhile.
    pub(crate) fn camera_kept(&self, wanted: Option<&DeviceId>, kept: Option<&DeviceId>) {
        let id = |camera: Option<&DeviceId>| camera.map_or(String::new(), |c| c.0.to_string());
        let (kind, kept) = (DeviceKind::Camera, id(kept));
        if self.device(kind).0 != id(wanted) {
            return;
        }
        let name = self.camera_names().get(&kept).cloned().unwrap_or_default();
        if let Err(e) = self.pick_device(kind, &kept, &name) {
            tracing::warn!(target: "owncord_client", error = %e, "the camera in use was not saved");
        }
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

    /// The second camera does not work, and the first goes on.
    #[test]
    fn a_camera_kept_in_use_is_saved_with_its_own_name() {
        let store = SettingsStore::new();
        let camera = DeviceKind::Camera;
        let id = |s: &str| DeviceId(Arc::from(s));
        store
            .pick_device(DeviceKind::AudioInput, "mic", "Desk mic")
            .unwrap();
        store
            .pick_device(DeviceKind::AudioOutput, "ears", "Headset")
            .unwrap();
        store.pick_device(camera, "a", "Webcam").unwrap();
        store.pick_device(camera, "b", "Capture card").unwrap();
        store.camera_kept(Some(&id("b")), Some(&id("a")));
        assert_eq!(store.device(camera), ("a".into(), "Webcam".into()));
        let mic = store.device(DeviceKind::AudioInput);
        assert_eq!(mic, ("mic".into(), "Desk mic".into()));
        let ears = store.device(DeviceKind::AudioOutput);
        assert_eq!(ears, ("ears".into(), "Headset".into()));

        // Another was picked before the answer came.
        store.pick_device(camera, "b", "Capture card").unwrap();
        store.pick_device(camera, "c", "Phone").unwrap();
        store.camera_kept(Some(&id("b")), Some(&id("a")));
        assert_eq!(store.device(camera), ("c".into(), "Phone".into()));
        store.camera_kept(Some(&id("c")), Some(&id("a")));
        assert_eq!(store.device(camera), ("a".into(), "Webcam".into()));
        // The system's own camera has neither.
        store.pick_device(camera, "b", "Capture card").unwrap();
        store.camera_kept(Some(&id("b")), None);
        assert_eq!(store.device(camera), Default::default());
    }
}
