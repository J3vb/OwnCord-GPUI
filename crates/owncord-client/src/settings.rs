//! The authoritative settings store, tokio side (section 10.6). Step 1 has
//! two key groups and no persistence; the `SettingsRegistry` and the
//! persisted document come with the settings lane.

use owncord_voice_api::DeviceSelection;
use tokio::sync::watch;

/// Network settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetworkSettings {
    /// Developer setting (NET-2): allow `http://` to a loopback address.
    pub allow_plain_loopback: bool,
}

/// One `watch` per key group; consumers subscribe to their group.
#[derive(Debug)]
pub struct SettingsStore {
    voice: watch::Sender<DeviceSelection>,
    network: watch::Sender<NetworkSettings>,
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsStore {
    /// Defaults everywhere.
    pub fn new() -> Self {
        Self {
            voice: watch::Sender::new(DeviceSelection::default()),
            network: watch::Sender::new(NetworkSettings::default()),
        }
    }

    /// The voice device selection.
    pub fn voice(&self) -> DeviceSelection {
        self.voice.borrow().clone()
    }

    /// Follows the voice group.
    pub fn subscribe_voice(&self) -> watch::Receiver<DeviceSelection> {
        self.voice.subscribe()
    }

    /// Replaces the voice group (no-op notification when unchanged).
    pub fn set_voice(&self, value: DeviceSelection) {
        self.voice.send_if_modified(|v| {
            let changed = *v != value;
            *v = value;
            changed
        });
    }

    /// The network group.
    pub fn network(&self) -> NetworkSettings {
        *self.network.borrow()
    }

    /// Follows the network group.
    pub fn subscribe_network(&self) -> watch::Receiver<NetworkSettings> {
        self.network.subscribe()
    }

    /// Replaces the network group.
    pub fn set_network(&self, value: NetworkSettings) {
        self.network.send_if_modified(|v| {
            let changed = *v != value;
            *v = value;
            changed
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_values_do_not_notify() {
        let s = SettingsStore::new();
        let rx = s.subscribe_network();
        s.set_network(NetworkSettings::default());
        assert!(!rx.has_changed().unwrap_or(true));
        s.set_network(NetworkSettings {
            allow_plain_loopback: true,
        });
        assert!(rx.has_changed().unwrap_or(false));
        assert!(s.network().allow_plain_loopback);
    }
}
