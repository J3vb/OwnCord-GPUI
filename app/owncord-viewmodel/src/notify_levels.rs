//! `NotifyLevels`: the user's own notification choices as the screens and
//! the alert policy read them (D-232). The choices live in the client's
//! [`NotifyChoices`] and the global level in the settings; this entity is
//! how a change to either reaches what draws them.

use std::sync::Arc;
use std::time::Duration;

use gpui::Context;
use owncord_client::notify::Level;
use owncord_client::notify_choices::{AdminLevels, Mute, default_level};
use owncord_client::settings::registry;
use owncord_client::types::{ChannelId, NotificationLevel};
use owncord_client::{NotifyChoices, SettingGroup, SettingsStore};

/// The notification choices of every server, by server key.
#[derive(Debug, Default)]
pub struct NotifyLevels {
    choices: Arc<NotifyChoices>,
    settings: Arc<SettingsStore>,
}

impl NotifyLevels {
    /// The saved choices, with the global level from `settings`.
    #[must_use]
    pub fn new(choices: Arc<NotifyChoices>, settings: Arc<SettingsStore>) -> Self {
        Self { choices, settings }
    }

    /// The choices, to read.
    #[must_use]
    pub fn choices(&self) -> &NotifyChoices {
        &self.choices
    }

    /// The level for every server without one of its own.
    #[must_use]
    pub fn global(&self) -> Level {
        let set = self.settings.group(SettingGroup::Notifications);
        Level::parse(set.text(registry::NOTIFICATION_LEVEL)).unwrap_or(Level::Mentions)
    }

    /// The level in force for `channel` of `server`.
    #[must_use]
    pub fn level(&self, server: &str, channel: ChannelId, admin: AdminLevels) -> Level {
        self.choices.level(server, channel, self.global(), admin)
    }

    /// The level a channel of `server` follows without one of its own.
    #[must_use]
    pub fn inherited(&self, server: &str, admin: AdminLevels) -> Level {
        self.choices.inherited(server, self.global(), admin)
    }

    /// The level a server's admin default gives, while it is what counts for
    /// someone without a choice of their own; `None` when the global level
    /// does (no default, or one louder than it).
    #[must_use]
    pub fn admin_default(&self, server: NotificationLevel) -> Option<Level> {
        let admin = AdminLevels {
            server,
            ..AdminLevels::NONE
        };
        let level = default_level(Level::All, admin);
        (server != NotificationLevel::Unset && level <= self.global()).then_some(level)
    }

    /// Sets or clears the user's level for `server`.
    pub fn set_server_level(&mut self, server: &str, level: Option<Level>, cx: &mut Context<Self>) {
        self.choices.set_server_level(server, level);
        cx.notify();
    }

    /// Sets or clears the user's level for `channel` of `server`.
    pub fn set_channel_level(
        &mut self,
        server: &str,
        channel: ChannelId,
        level: Option<Level>,
        cx: &mut Context<Self>,
    ) {
        self.choices.set_channel_level(server, channel, level);
        cx.notify();
    }

    /// Mutes `channel` from now for `length`, or until it is turned off.
    pub fn mute(
        &mut self,
        server: &str,
        channel: ChannelId,
        length: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.choices.set_mute(server, channel, length, now_ms());
        cx.notify();
    }

    /// Ends the mute of `channel`.
    pub fn unmute(&mut self, server: &str, channel: ChannelId, cx: &mut Context<Self>) {
        self.choices.unmute(server, channel);
        cx.notify();
    }

    /// The mute of `channel` that holds now.
    #[must_use]
    pub fn muted(&self, server: &str, channel: ChannelId) -> Option<Mute> {
        self.choices.mute(server, channel, now_ms())
    }

    /// The mutes of `server` that hold now, by channel id.
    #[must_use]
    pub fn mutes(&self, server: &str) -> Vec<(ChannelId, Mute)> {
        self.choices.mutes(server, now_ms())
    }

    /// Drops every choice for `server`, which the user removed.
    pub fn forget_server(&mut self, server: &str, cx: &mut Context<Self>) {
        self.choices.forget_server(server);
        cx.notify();
    }

    /// Drops the mutes that ended.
    pub fn end_mutes(&mut self, cx: &mut Context<Self>) {
        if self.choices.end_mutes(now_ms()) {
            cx.notify();
        }
    }

    /// How long until the next timed mute ends, on any server; zero for one
    /// that ended and is still to be dropped.
    #[must_use]
    pub fn next_end(&self) -> Option<Duration> {
        let left = self.choices.next_end()?.saturating_sub(now_ms());
        Some(Duration::from_millis(u64::try_from(left).unwrap_or(0)))
    }
}

/// The clock mutes are measured on, in unix milliseconds.
fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}
