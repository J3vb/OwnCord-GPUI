//! The microphone, speakers and camera the user picked. A pick is saved by its
//! id, which says nothing to a person, so the device's name is kept with it:
//! that is what shows while the device is not connected.

use std::sync::Arc;

use owncord_voice_api::DeviceKind;

use super::registry::{self, MAX_DEVICE_ID_BYTES, SettingValue};
use super::store::SettingsStore;

/// The setting that holds the picked device of `kind`.
#[must_use]
pub const fn device_key(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::AudioInput => registry::INPUT_DEVICE,
        DeviceKind::AudioOutput => registry::OUTPUT_DEVICE,
        DeviceKind::Camera => registry::CAMERA_DEVICE,
    }
}

const fn name_key(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::AudioInput => registry::INPUT_DEVICE_NAME,
        DeviceKind::AudioOutput => registry::OUTPUT_DEVICE_NAME,
        DeviceKind::Camera => registry::CAMERA_DEVICE_NAME,
    }
}

/// What follows a kept name: the id it belongs to. A pick made without a name
/// then never shows the name of the one before.
fn of(id: &str) -> String {
    format!(" [{id}]")
}

impl SettingsStore {
    /// Picks the device `id` for `kind` (empty: the system's default), called
    /// `name` where that is known. An id that cannot be kept changes nothing;
    /// the system gives none that long.
    pub fn pick_device(&self, kind: DeviceKind, id: &str, name: Option<&str>) {
        let kept = name.filter(|_| !id.is_empty()).map(|name| {
            let of = of(id);
            let room = MAX_DEVICE_ID_BYTES.saturating_sub(of.len());
            let mut kept: String = name.chars().filter(|c| !c.is_control()).collect();
            while kept.len() > room {
                kept.pop();
            }
            if kept.is_empty() { kept } else { kept + &of }
        });
        let text = |value: &str| SettingValue::Text(Arc::from(value));
        self.set_many(&[
            (device_key(kind), text(id)),
            (name_key(kind), text(&kept.unwrap_or_default())),
        ])
        .ok();
    }

    /// What the picked device of `kind` was called when it was last seen.
    #[must_use]
    pub fn device_name(&self, kind: DeviceKind) -> Option<String> {
        let kept = self.text(name_key(kind));
        let name = kept.strip_suffix(&of(&self.text(device_key(kind))))?;
        Some(name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIC: DeviceKind = DeviceKind::AudioInput;

    #[test]
    fn a_name_belongs_to_the_pick_it_was_kept_with() {
        let store = SettingsStore::new();
        assert_eq!(store.device_name(MIC), None);
        store.pick_device(MIC, "usb:1", Some("Desk [left]\n"));
        assert_eq!(store.text(registry::INPUT_DEVICE), "usb:1");
        assert_eq!(store.device_name(MIC).as_deref(), Some("Desk [left]"));
        // Set without a name, as by an older version.
        let other = SettingValue::Text("usb:2".into());
        store.set(registry::INPUT_DEVICE, other).unwrap();
        assert_eq!(store.device_name(MIC), None);
        store.pick_device(MIC, "", Some("Desk"));
        assert_eq!(store.device_name(MIC), None, "the default has no name");
        assert_eq!(store.text(registry::INPUT_DEVICE_NAME), "");
    }

    #[test]
    fn a_long_name_is_cut_and_the_pick_still_counts() {
        let store = SettingsStore::new();
        store.pick_device(MIC, "usb:1", Some(&"é".repeat(400)));
        let name = store.device_name(MIC).unwrap();
        assert!(name.len() > 400 && name.chars().all(|c| c == 'é'));
        let long = "x".repeat(MAX_DEVICE_ID_BYTES);
        store.pick_device(MIC, &long, Some("Desk"));
        assert_eq!(store.text(registry::INPUT_DEVICE), long);
        assert_eq!(store.device_name(MIC), None);
    }
}
