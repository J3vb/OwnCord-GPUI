//! Names that tell the devices of a list apart: two equal headsets share a
//! name. Cameras have names of their own already (D-282).
//!
//! The rule is that of `cameraLabels` in J3vb/OwnCord
//! `Client/src/features/voice/native/devices.ts` (AGPL-3.0).

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::DeviceInfo;
use owncord_ui::{Key, Text};

/// `devices`, those of one kind that share a name numbered in their order.
pub(crate) fn told_apart(mut devices: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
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
            let text = Text::new(Key::DeviceNumbered).arg("n", n.to_string());
            d.name = Arc::from(&*text.arg("name", d.name.to_string()).resolve());
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{DeviceId, DeviceKind};

    use super::*;

    #[test]
    fn devices_with_one_name_are_told_apart() {
        let device = |(id, kind, name): (&str, DeviceKind, &str)| DeviceInfo {
            id: DeviceId(id.into()),
            name: name.into(),
            kind,
            is_default: false,
            facing: None,
        };
        let list = [
            ("a", DeviceKind::AudioInput, "Desk mic"),
            ("b", DeviceKind::AudioInput, "Headset"),
            ("c", DeviceKind::AudioInput, "Headset"),
            // The speaker of the headset is no microphone.
            ("d", DeviceKind::AudioOutput, "Headset"),
        ];
        let told = told_apart(list.map(device).to_vec());
        let names: Vec<_> = told.iter().map(|d| (&*d.id.0, &*d.name)).collect();
        assert_eq!(
            names,
            [
                ("a", "Desk mic"),
                ("b", "Headset (1)"),
                ("c", "Headset (2)"),
                ("d", "Headset"),
            ]
        );
    }
}
