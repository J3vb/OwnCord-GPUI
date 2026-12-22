//! The Notifications settings in effect (D-145): popups, chimes, the
//! taskbar flash and badge follow `notifications.*` in the settings store.

use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::notify::AlertPrefs;
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};

struct NotificationSettings(Arc<SettingsStore>);

impl Global for NotificationSettings {}

/// Reads the switches from `store` from now on and redraws the taskbar
/// badge when they change.
pub fn follow(store: Arc<SettingsStore>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::Notifications);
    cx.set_global(NotificationSettings(store));
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            cx.update(crate::platform::push_badge);
        }
    })
    .detach();
}

/// The alert switches as set; the defaults before [`follow`].
pub fn prefs(cx: &App) -> AlertPrefs {
    let mut prefs = AlertPrefs::default();
    if let Some(NotificationSettings(store)) = cx.try_global::<NotificationSettings>() {
        let on = store.group(SettingGroup::Notifications);
        prefs.desktop_notifications = on.bool(registry::DESKTOP_NOTIFICATIONS);
        prefs.flash_taskbar = on.bool(registry::FLASH_TASKBAR);
        prefs.message_sound = on.bool(registry::SOUND_MESSAGE);
        prefs.mention_sound = on.bool(registry::SOUND_MENTION);
        prefs.suppress_everyone = on.bool(registry::SUPPRESS_EVERYONE);
    }
    prefs
}

/// Whether the taskbar shows the unread count; on before [`follow`].
pub fn badge_on(cx: &App) -> bool {
    cx.try_global::<NotificationSettings>()
        .is_none_or(|NotificationSettings(store)| {
            store
                .group(SettingGroup::Notifications)
                .bool(registry::UNREAD_BADGE)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::SettingValue;

    #[gpui::test]
    fn the_switches_follow_the_store(cx: &mut gpui::TestAppContext) {
        assert!(cx.update(|cx| prefs(cx).desktop_notifications && badge_on(cx)));
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx));
        assert!(cx.update(|cx| prefs(cx).desktop_notifications && badge_on(cx)));
        store
            .set(registry::DESKTOP_NOTIFICATIONS, SettingValue::Bool(false))
            .unwrap();
        store
            .set(registry::UNREAD_BADGE, SettingValue::Bool(false))
            .unwrap();
        cx.run_until_parked();
        assert!(!cx.update(|cx| prefs(cx).desktop_notifications));
        assert!(!cx.update(|cx| badge_on(cx)));
    }
}
