//! The Notifications settings in effect (D-145): popups, chimes, the
//! taskbar flash and badge follow `notifications.*` in the settings store.

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Entity, Global, Subscription, Task, WeakEntity};
use owncord_client::notify::AlertPrefs;
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::NotifyLevels;

struct NotificationSettings(Arc<SettingsStore>);

impl Global for NotificationSettings {}

/// Reads the switches from `store` from now on; when they change, the unread
/// state is counted again and the badges are drawn again.
pub fn follow(store: Arc<SettingsStore>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::Notifications);
    cx.set_global(NotificationSettings(store));
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            cx.update(|cx| {
                // The level for every server is one of them.
                levels_changed(cx);
                crate::desktop::tray::recount(cx);
            });
        }
    })
    .detach();
}

/// The longest wait for the end of a mute: the timer stands still while the
/// computer sleeps, and the clock can be set.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Takes ended mutes out of `levels` as they end, so what draws them
/// changes, while the returned subscription lives.
pub fn end_mutes(levels: &Entity<NotifyLevels>, cx: &mut App) -> Subscription {
    // Those that ended while the app was closed.
    levels.update(cx, |l, cx| l.end_mutes(cx));
    cx.set_global(SavedLevels(levels.downgrade()));
    let mut timer = wait_for_end(levels, cx);
    cx.observe(levels, move |levels, cx| {
        drop(std::mem::replace(&mut timer, wait_for_end(&levels, cx)));
    })
}

struct SavedLevels(WeakEntity<NotifyLevels>);

impl Global for SavedLevels {}

/// Tells what counts, draws or times by the notification choices that they
/// changed underneath: an import, or the level for every server.
pub fn levels_changed(cx: &mut App) {
    if let Some(SavedLevels(levels)) = cx.try_global::<SavedLevels>() {
        let levels = levels.clone();
        levels.update(cx, |_, cx| cx.notify()).ok();
    }
}

/// Waits for each end and drops what ended, until no timed mute is left.
fn wait_for_end(levels: &Entity<NotifyLevels>, cx: &mut App) -> Option<Task<()>> {
    let mut next = levels.read(cx).next_end();
    next?;
    let weak = levels.downgrade();
    Some(cx.spawn(async move |cx| {
        while let Some(left) = next {
            let wait = left.min(LONGEST_WAIT);
            cx.background_executor().timer(wait).await;
            next = weak
                .update(cx, |l, cx| {
                    l.end_mutes(cx);
                    l.next_end()
                })
                .ok()
                .flatten();
        }
    }))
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

/// Whether the taskbar and the tray show the unread count; on before [`follow`].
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
