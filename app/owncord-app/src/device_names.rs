//! Names that tell the devices of a list apart: a laptop's colour camera and
//! its infrared one share a name, and so do two equal webcams.
//!
//! The rule is that of `cameraLabels` in J3vb/OwnCord
//! `Client/src/features/voice/native/devices.ts` (AGPL-3.0).

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::DeviceInfo;
use owncord_ui::{Key, Text};

/// `devices` with an infrared camera named as such, and those of one kind
/// that still share a name numbered in their order.
pub(crate) fn told_apart(mut devices: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
    for d in devices.iter_mut().filter(|d| d.infrared) {
        d.name = worded(Text::new(Key::DeviceInfrared), &d.name);
    }
    let mut same = HashMap::new();
    for d in &devices {
        *same.entry((d.kind, Arc::clone(&d.name))).or_insert(0) += 1;
    }
    same.retain(|_, n| *n > 1);
    let mut seen = HashMap::new();
    for d in &mut devices {
        let key = (d.kind, Arc::clone(&d.name));
        if same.contains_key(&key) {
            let n = seen.entry(key).or_insert(0);
            *n += 1;
            d.name = worded(
                Text::new(Key::DeviceNumbered).arg("n", n.to_string()),
                &d.name,
            );
        }
    }
    devices
}

fn worded(text: Text, name: &str) -> Arc<str> {
    Arc::from(&*text.arg("name", name.to_owned()).resolve())
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{DeviceId, DeviceKind};

    use super::*;

    #[test]
    fn devices_with_one_name_are_told_apart() {
        let device = |(id, kind, name, infrared): (&str, DeviceKind, &str, bool)| DeviceInfo {
            id: DeviceId(id.into()),
            name: name.into(),
            kind,
            is_default: false,
            infrared,
        };
        let list = [
            ("a", DeviceKind::Camera, "Laptop", false),
            ("b", DeviceKind::Camera, "Laptop", true),
            ("c", DeviceKind::Camera, "Webcam", false),
            ("d", DeviceKind::Camera, "Webcam", false),
            // The microphone in the webcam is no camera.
            ("e", DeviceKind::AudioInput, "Webcam", false),
        ];
        let told = told_apart(list.map(device).to_vec());
        let names: Vec<_> = told.iter().map(|d| (&*d.id.0, &*d.name)).collect();
        assert_eq!(
            names,
            [
                ("a", "Laptop"),
                ("b", "Laptop (infrared)"),
                ("c", "Webcam (1)"),
                ("d", "Webcam (2)"),
                ("e", "Webcam"),
            ]
        );
    }
}
