//! The settings window's tabs (UI-15), in the current client's order
//! (`Client/src/features/settings/settingsTabs.ts` in J3vb/OwnCord): the
//! user's own settings, then the app's.

/// A settings tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    /// Profile, password, two-factor, sessions.
    Account,
    /// Privacy and safety.
    PrivacySafety,
    /// Files the user uploaded.
    MyUploads,
    /// Theme, text size, density.
    Appearance,
    /// Motion, contrast, saturation.
    Accessibility,
    /// Devices and levels.
    VoiceVideo,
    /// Media in messages.
    TextImages,
    /// Desktop notifications and sounds.
    Notifications,
    /// Shortcuts.
    Keybinds,
    /// Hiding personal details while streaming.
    StreamerMode,
    /// Developer and network options.
    Advanced,
    /// Diagnostics and logs.
    Logs,
    /// Version and licences.
    About,
}

/// Which heading a tab sits under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsGroup {
    /// USER SETTINGS.
    User,
    /// APP SETTINGS.
    App,
}

impl SettingsTab {
    /// Every tab, in nav order.
    pub const ALL: [Self; 13] = [
        Self::Account,
        Self::PrivacySafety,
        Self::MyUploads,
        Self::Appearance,
        Self::Accessibility,
        Self::VoiceVideo,
        Self::TextImages,
        Self::Notifications,
        Self::Keybinds,
        Self::StreamerMode,
        Self::Advanced,
        Self::Logs,
        Self::About,
    ];

    /// The heading it sits under.
    pub fn group(self) -> SettingsGroup {
        match self {
            Self::Account | Self::PrivacySafety | Self::MyUploads => SettingsGroup::User,
            _ => SettingsGroup::App,
        }
    }

    /// A stable id (element ids, tests).
    pub fn id(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::PrivacySafety => "privacy-safety",
            Self::MyUploads => "my-uploads",
            Self::Appearance => "appearance",
            Self::Accessibility => "accessibility",
            Self::VoiceVideo => "voice-video",
            Self::TextImages => "text-images",
            Self::Notifications => "notifications",
            Self::Keybinds => "keybinds",
            Self::StreamerMode => "streamer-mode",
            Self::Advanced => "advanced",
            Self::Logs => "logs",
            Self::About => "about",
        }
    }
}
