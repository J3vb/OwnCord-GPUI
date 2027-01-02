//! The Notifications page: what alerts the user (UI-15) and the app's sounds
//! in groups of tiles (UI-37), whose arrows play a preview.
//!
//! The preview follows J3vb/OwnCord (AGPL-3.0),
//! `Client/src/lib/media/soundPreview.ts`: one at a time, a tile's sounds
//! one after another with a pause between them, and it ends with the page.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::sounds::SoundSwitch;
use owncord_ui::kit::{Button, ButtonKind, SliderField};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::SettingsActions;
use crate::controls::{SetSwitch, on_off};
use crate::notify_lists::Lists;
use crate::pages::{self, SetSegment, Setting, row, section};

mod play_button;
mod sounds;

/// The silence between two sounds of one preview.
pub const PREVIEW_GAP: Duration = Duration::from_millis(300);

/// The alert switches: key, label and description.
const ALERTS: &[(&str, Key, Key)] = &[
    (
        registry::DESKTOP_NOTIFICATIONS,
        Key::SettingsDesktopNotifications,
        Key::SettingsDesktopNotificationsDesc,
    ),
    (
        registry::FLASH_TASKBAR,
        Key::SettingsFlashTaskbar,
        Key::SettingsFlashTaskbarDesc,
    ),
    (
        registry::SUPPRESS_EVERYONE,
        Key::SettingsSuppressEveryone,
        Key::SettingsSuppressEveryoneDesc,
    ),
    (
        registry::UNREAD_BADGE,
        Key::SettingsUnreadBadge,
        Key::SettingsUnreadBadgeDesc,
    ),
];

/// The switches a phone does not have: it has no taskbar.
const DESKTOP_ONLY: [&str; 2] = [registry::FLASH_TASKBAR, registry::UNREAD_BADGE];

/// The label and the description of an alert switch on a phone, where the
/// notifications are not "desktop" ones.
fn phone_words(key: &str, desktop: (Key, Key)) -> (Key, Key) {
    if key == registry::DESKTOP_NOTIFICATIONS {
        (Key::TabNotifications, Key::SettingsPhoneNotificationsDesc)
    } else {
        desktop
    }
}

/// The levels: setting value and label, in `Level::CHOICES` order.
const LEVELS: &[(&str, Key)] = &[
    ("all", Key::NotifyLevelAll),
    ("mentions", Key::NotifyLevelMentions),
    ("nothing", Key::NotifyLevelNothing),
];

/// The headings and notes the settings search finds beside those.
pub const SEARCH_NOTES: &[Key] = &[
    Key::SettingsNotificationsHeading,
    Key::SettingsLevelDesc,
    Key::SettingsServerLevelDesc,
    Key::SettingsChannelsHeading,
    Key::SettingsMutedChannelsDesc,
    Key::SettingsChannelLevelsDesc,
    #[cfg(not(target_os = "ios"))]
    Key::SettingsDesktopNotificationsDesc,
    #[cfg(target_os = "ios")]
    Key::SettingsPhoneNotificationsDesc,
    #[cfg(not(target_os = "ios"))]
    Key::SettingsFlashTaskbarDesc,
    Key::SettingsSuppressEveryoneDesc,
    #[cfg(not(target_os = "ios"))]
    Key::SettingsUnreadBadgeDesc,
    Key::SettingsSoundsHeading,
    Key::SettingsSoundVolumeDesc,
    Key::SettingsSoundStyleDesc,
    Key::SettingsSoundsMessagesDesc,
    Key::SettingsSoundsCallsDesc,
    Key::SettingsSoundsVoiceDesc,
    #[cfg(not(any(windows, target_os = "ios")))]
    Key::SettingsPermissionUnknownDesc,
];

/// What the settings search finds on this page.
pub const SEARCH_LABELS: &[Setting] = &[
    Setting::new(registry::NOTIFICATION_LEVEL, Key::SettingsLevel),
    Setting::new("", Key::SettingsMutedChannels),
    Setting::new("", Key::SettingsChannelLevels),
    Setting::new("", Key::SettingsPermission),
    Setting::new(
        registry::DESKTOP_NOTIFICATIONS,
        if cfg!(target_os = "ios") {
            Key::TabNotifications
        } else {
            Key::SettingsDesktopNotifications
        },
    ),
    #[cfg(not(target_os = "ios"))]
    Setting::new(registry::FLASH_TASKBAR, Key::SettingsFlashTaskbar),
    Setting::new(registry::SUPPRESS_EVERYONE, Key::SettingsSuppressEveryone),
    #[cfg(not(target_os = "ios"))]
    Setting::new(registry::UNREAD_BADGE, Key::SettingsUnreadBadge),
    Setting::new(registry::SOUND_VOLUME, Key::SettingsSoundVolume),
    Setting::new(registry::SOUND_STYLE, Key::SettingsSoundStyle),
    Setting::new(registry::SOUNDS_MESSAGES, Key::SettingsSoundsMessages),
    Setting::new(registry::SOUNDS_CALLS, Key::SettingsSoundsCalls),
    Setting::new(registry::SOUNDS_VOICE, Key::SettingsSoundsVoice),
    Setting::new(registry::SOUND_MESSAGE, Key::SettingsSoundMessage),
    Setting::new(registry::SOUND_MENTION, Key::SettingsSoundMention),
    Setting::new(registry::SOUND_RING, Key::SettingsSoundRing),
    Setting::new(registry::SOUND_RINGBACK, Key::SettingsSoundRingback),
    Setting::new(registry::SOUND_JOIN_LEAVE, Key::SettingsSoundJoinLeave),
    Setting::new(registry::SOUND_MUTE_DEAFEN, Key::SettingsSoundMuteDeafen),
    Setting::new(registry::SOUND_TALK, Key::SettingsSoundTalk),
    Setting::new(registry::SOUND_STREAM, Key::SettingsSoundStream),
    Setting::new(registry::SOUND_CONNECTION, Key::SettingsSoundConnection),
];

/// Whether the system lets a window ask for attention: Wayland does not.
pub fn can_flash(cx: &App) -> bool {
    cx.compositor_name() != "Wayland"
}

/// The part of a setting's key after its group: names its control.
fn short(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// A preview that plays.
struct Preview {
    switch: SoundSwitch,
    /// The sound playing now.
    sound: u64,
    /// Starts the next one, then ends the preview.
    _next: Task<()>,
}

/// The page.
pub struct NotificationsPage {
    pub(crate) models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    volume: SliderField,
    level_focus: [FocusHandle; 3],
    style_focus: [FocusHandle; 2],
    /// Each tile, and its arrow.
    tile_focus: Vec<[FocusHandle; 2]>,
    preview: Option<Preview>,
    /// Whether the system shows our notifications, once it said so.
    allowed: Option<bool>,
    asking: Option<Task<()>>,
    pub(crate) lists: Lists,
    _subscriptions: Vec<Subscription>,
}

impl NotificationsPage {
    /// The page over `models`, changing settings through `actions`.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pair = |cx: &mut Context<Self>| {
            std::array::from_fn::<_, 2, _>(|_| cx.focus_handle().tab_stop(true))
        };
        let volume = SliderField::new(0, 100, 5, 100, cx);
        let changed = volume.subscribe(window, cx, |this: &mut Self, value, _, cx| {
            this.set(registry::SOUND_VOLUME, SettingValue::Int(value), cx);
        });
        let let_go = volume.subscribe_released(window, cx, |this: &mut Self, _, _, cx| {
            // Lets the user hear how loud that is.
            this.stop_preview(cx);
            this.play_from(SoundSwitch::Message, 0, cx);
        });
        let m = models.read(cx);
        let (levels, servers) = (m.notify_levels.clone(), m.servers.clone());
        let (tree, direct) = (m.shown_tree().clone(), m.direct.clone());
        let subs = vec![
            changed,
            let_go,
            cx.observe_in(&levels, window, |this, _, w, cx| this.sync_lists(w, cx)),
            cx.observe_in(&servers, window, |this, _, w, cx| this.sync_lists(w, cx)),
            cx.observe_in(&tree, window, |this, _, w, cx| this.sync_lists(w, cx)),
            cx.observe_in(&direct, window, |this, _, w, cx| this.sync_lists(w, cx)),
            // The user may come back from the system's settings.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.ask_permission(cx);
                }
            }),
        ];
        Self {
            models,
            actions,
            volume,
            level_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            lists: Lists::new(cx),
            style_focus: pair(cx),
            tile_focus: SoundSwitch::ALL.iter().map(|_| pair(cx)).collect(),
            preview: None,
            allowed: None,
            asking: None,
            _subscriptions: subs,
        }
    }

    /// The window opened: the slider shows what is saved.
    pub fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_saved_volume(window, cx);
        self.sync_lists(window, cx);
        self.ask_permission(cx);
    }

    /// Puts the slider where the saved volume is.
    pub(crate) fn show_saved_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.actions.store().int(registry::SOUND_VOLUME);
        self.volume.set_value(saved, window, cx);
        cx.notify();
    }

    /// Where the thumb of the volume slider stands.
    #[must_use]
    pub fn volume_shown(&self, cx: &App) -> i64 {
        self.volume.value(cx)
    }

    fn ask_permission(&mut self, cx: &mut Context<Self>) {
        let answer = self.actions.notifications_allowed(cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let allowed = answer.await;
            this.update(cx, |this, cx| {
                if this.allowed != allowed {
                    this.allowed = allowed;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// What the system says about our notifications. Windows and an iPhone
    /// say it after a moment, the other systems never do.
    fn permission(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.allowed.is_none() && cfg!(any(windows, target_os = "ios")) {
            return None;
        }
        let blocked = self.allowed == Some(false);
        let t = *Theme::of(cx);
        let c = t.colors;
        let (label, color, desc) = match self.allowed {
            Some(true) => (Key::SettingsPermissionAllowed, c.text_muted, None),
            Some(false) => (
                Key::SettingsPermissionBlocked,
                c.text_danger,
                Some(Key::SettingsPermissionBlockedDesc),
            ),
            None => (
                Key::SettingsPermissionUnknown,
                c.text_muted,
                Some(Key::SettingsPermissionUnknownDesc),
            ),
        };
        let desc = desc.map(|key| Text::new(key).resolve());
        let actions = Rc::clone(&self.actions);
        let control = div()
            .debug_selector(|| "settings-permission".into())
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .text_size(t.text.sm)
                    .text_color(color)
                    .child(Text::new(label).resolve()),
            )
            .when(blocked, |d| {
                let allow = Button::new(
                    "settings-permission-allow",
                    ButtonKind::Secondary,
                    Text::new(Key::SettingsPermissionAllow),
                )
                .on_click(move |_, cx| actions.open_notification_settings(cx));
                d.child(
                    div()
                        .debug_selector(|| "settings-permission-allow".into())
                        .child(allow),
                )
            });
        Some(row(Key::SettingsPermission, desc, control, cx))
    }

    fn set(&mut self, key: &'static str, value: SettingValue, cx: &mut Context<Self>) {
        self.actions.store().set(key, value).ok();
        cx.notify();
    }

    fn is_on(&self, key: &str) -> bool {
        self.actions.store().bool(key)
    }

    /// Plays what `switch` controls, or stops it while it plays. Another
    /// preview ends first.
    pub fn toggle_preview(&mut self, switch: SoundSwitch, cx: &mut Context<Self>) {
        let same = self.preview.as_ref().is_some_and(|p| p.switch == switch);
        self.stop_preview(cx);
        if !same {
            self.play_from(switch, 0, cx);
        }
    }

    /// Ends the preview, if one plays.
    pub fn stop_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.preview.take() {
            self.actions.stop_sound(p.sound, cx);
            cx.notify();
        }
    }

    /// Whose preview plays now.
    #[must_use]
    pub fn previewing(&self) -> Option<SoundSwitch> {
        self.preview.as_ref().map(|p| p.switch)
    }

    /// Plays `switch`'s sounds from number `at` on.
    fn play_from(&mut self, switch: SoundSwitch, at: usize, cx: &mut Context<Self>) {
        cx.notify();
        let started = switch
            .preview()
            .get(at)
            .and_then(|sound| self.actions.play_sound(*sound, cx));
        let Some((sound, length)) = started else {
            self.preview = None;
            return;
        };
        let last = at + 1 >= switch.preview().len();
        let wait = if last { length } else { length + PREVIEW_GAP };
        let timer = cx.background_executor().timer(wait);
        let next = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                // This task is the preview's own: it must outlive the call.
                let spent = this.preview.take();
                this.play_from(switch, at + 1, cx);
                drop(spent);
            })
            .ok();
        });
        self.preview = Some(Preview {
            switch,
            sound,
            _next: next,
        });
    }

    fn alerts(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (flash, phone) = (can_flash(cx), Theme::of(cx).layout.touch);
        let rows: Vec<AnyElement> = ALERTS
            .iter()
            .filter(|(key, ..)| *key != registry::FLASH_TASKBAR || flash)
            .filter(|(key, ..)| !(phone && DESKTOP_ONLY.contains(key)))
            .map(|&(key, label, desc)| {
                let (label, desc) = if phone {
                    phone_words(key, (label, desc))
                } else {
                    (label, desc)
                };
                let set: SetSwitch<Self> = Rc::new(move |this, on, cx| {
                    this.set(key, SettingValue::Bool(on), cx);
                });
                let control = on_off(short(key), self.is_on(key), true, set, cx);
                let blocked = key == registry::DESKTOP_NOTIFICATIONS && self.allowed == Some(false);
                let desc = if blocked {
                    Key::SettingsDesktopNotificationsBlocked
                } else {
                    desc
                };
                row(label, Some(Text::new(desc).resolve()), control, cx)
            })
            .collect();
        let rows = std::iter::once(self.global_level(window, cx))
            .chain(self.server_level(cx))
            .chain(self.permission(cx))
            .chain(rows);
        section(Key::SettingsNotificationsHeading, rows, cx)
    }

    fn global_level(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let saved = self.models.read(cx).notify_levels.read(cx).global();
        let chosen = LEVELS.iter().position(|(v, _)| *v == saved.as_str());
        let me = cx.entity().downgrade();
        let set: SetSegment = Rc::new(move |i, _, cx| {
            let Some((value, _)) = LEVELS.get(i) else {
                return;
            };
            me.update(cx, |this, cx| {
                let value = SettingValue::Text(Arc::from(*value));
                this.set(registry::NOTIFICATION_LEVEL, value, cx);
            })
            .ok();
        });
        let control = pages::segments(
            "level",
            LEVELS,
            &self.level_focus,
            chosen.unwrap_or(0),
            true,
            set,
            window,
            cx,
        );
        let desc = Some(Text::new(Key::SettingsLevelDesc).resolve());
        row(Key::SettingsLevel, desc, control, cx)
    }
}

impl Render for NotificationsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(self.alerts(window, cx))
            .child(self.sounds(window, cx))
            .children(self.channels(cx))
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::sounds::SoundGroup;

    use super::*;

    #[test]
    fn every_control_is_found_by_the_search() {
        let found = |key: &str| SEARCH_LABELS.iter().any(|s| s.key == key);
        assert!(ALERTS.iter().all(|(k, ..)| found(k)));
        assert!(SoundSwitch::ALL.iter().all(|s| found(s.key())));
        assert!(SoundGroup::ALL.iter().all(|g| found(g.key())));
        assert!(found(registry::NOTIFICATION_LEVEL));
        assert!(found(registry::SOUND_VOLUME) && found(registry::SOUND_STYLE));
    }
}
