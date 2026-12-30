//! The settings window: its tab and the requests to open and close it.

use super::Navigator;

impl Navigator {
    /// The settings window's tab, `None` when it is closed.
    pub fn settings(&self) -> Option<crate::SettingsTab> {
        self.settings
    }

    /// Opens the settings window on `tab`, or moves it there. Returns
    /// whether anything changed.
    pub fn open_settings(&mut self, tab: crate::SettingsTab) -> bool {
        let changed = self.settings != Some(tab);
        self.settings = Some(tab);
        self.last_settings = tab;
        changed
    }

    /// Opens the settings window on the tab it showed last (the first one
    /// at the start). Returns whether anything changed.
    pub fn reopen_settings(&mut self) -> bool {
        self.settings.is_none() && self.open_settings(self.last_settings)
    }

    /// The Account tab, once it shows, opens its devices list.
    pub fn request_devices(&mut self) {
        self.devices_requested = true;
    }

    /// Whether the devices list was asked for since the last call.
    pub fn take_devices_request(&mut self) -> bool {
        std::mem::take(&mut self.devices_requested)
    }

    /// The Account tab, once it shows, opens Edit profile.
    pub fn request_profile_editor(&mut self) {
        self.profile_editor_requested = true;
    }

    /// Whether Edit profile was asked for since the last call.
    pub fn take_profile_editor_request(&mut self) -> bool {
        std::mem::take(&mut self.profile_editor_requested)
    }

    /// Closes the settings window. Returns whether it was open.
    pub fn close_settings(&mut self) -> bool {
        self.settings_close_requested = false;
        self.settings.take().is_some()
    }

    /// Asks the settings window to close as its X does, which asks first
    /// when something would be lost. Returns whether it is open.
    pub fn request_close_settings(&mut self) -> bool {
        self.settings_close_requested = self.settings.is_some();
        self.settings_close_requested
    }

    /// Whether a close was asked for since the last call.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::take(&mut self.settings_close_requested)
    }
}
