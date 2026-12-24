//! The Notifications page: what alerts the user (UI-15) and the app's sounds
//! as tiles (UI-37). A tile turns its sound on or off; its arrow plays it,
//! whatever the switch says, and stops it when pressed again.
//!
//! The preview follows J3vb/OwnCord (AGPL-3.0),
//! `Client/src/lib/media/soundPreview.ts`: one at a time, a tile's sounds
//! one after another with a pause between them, and it ends with the page.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::sounds::SoundSwitch;
use owncord_ui::kit::{Button, ButtonKind, IconName, SliderField, icon, tooltip};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::SettingsActions;
use crate::notify_lists::Lists;
use crate::pages::{self, ON_OFF, SetSegment, Setting, row, section};
use crate::search::marked;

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

/// The levels: setting value and label, in `Level::CHOICES` order.
const LEVELS: &[(&str, Key)] = &[
    ("all", Key::NotifyLevelAll),
    ("mentions", Key::NotifyLevelMentions),
    ("nothing", Key::NotifyLevelNothing),
];

/// The sound styles: setting value and label.
const STYLES: &[(&str, Key)] = &[
    ("modern", Key::SettingsSoundModern),
    ("classic", Key::SettingsSoundClassic),
];

/// The headings and notes the settings search finds beside those.
pub const SEARCH_NOTES: &[Key] = &[
    Key::SettingsNotificationsHeading,
    Key::SettingsLevelDesc,
    Key::SettingsServerLevelDesc,
    Key::SettingsChannelsHeading,
    Key::SettingsMutedChannelsDesc,
    Key::SettingsChannelLevelsDesc,
    Key::SettingsDesktopNotificationsDesc,
    Key::SettingsFlashTaskbarDesc,
    Key::SettingsSuppressEveryoneDesc,
    Key::SettingsUnreadBadgeDesc,
    Key::SettingsSoundsHeading,
    Key::SettingsSoundTiles,
    Key::SettingsSoundTilesDesc,
];

/// What the settings search finds on this page.
pub const SEARCH_LABELS: &[Setting] = &[
    Setting::new(registry::NOTIFICATION_LEVEL, Key::SettingsLevel),
    Setting::new("", Key::SettingsMutedChannels),
    Setting::new("", Key::SettingsChannelLevels),
    // Only this system has the row.
    #[cfg(windows)]
    Setting::new("", Key::SettingsPermission),
    Setting::new(
        registry::DESKTOP_NOTIFICATIONS,
        Key::SettingsDesktopNotifications,
    ),
    Setting::new(registry::FLASH_TASKBAR, Key::SettingsFlashTaskbar),
    Setting::new(registry::SUPPRESS_EVERYONE, Key::SettingsSuppressEveryone),
    Setting::new(registry::UNREAD_BADGE, Key::SettingsUnreadBadge),
    Setting::new(registry::SOUND_VOLUME, Key::SettingsSoundVolume),
    Setting::new(registry::SOUND_STYLE, Key::SettingsSoundStyle),
    Setting::new(registry::SOUND_MESSAGE, Key::SettingsSoundMessage),
    Setting::new(registry::SOUND_MENTION, Key::SettingsSoundMention),
    Setting::new(registry::SOUND_RING, Key::SettingsSoundRing),
    Setting::new(registry::SOUND_RINGBACK, Key::SettingsSoundRingback),
    Setting::new(registry::SOUND_JOIN_LEAVE, Key::SettingsSoundJoinLeave),
    Setting::new(registry::SOUND_MUTE_DEAFEN, Key::SettingsSoundMuteDeafen),
    Setting::new(registry::SOUND_TALK, Key::VoiceKeyTalk),
    Setting::new(registry::SOUND_STREAM, Key::SettingsSoundStream),
    Setting::new(registry::SOUND_CONNECTION, Key::SettingsSoundConnection),
];

/// A tile's icon and name.
fn tile_look(switch: SoundSwitch) -> (IconName, Key) {
    match switch {
        SoundSwitch::Message => (IconName::MessageSquare, Key::SettingsSoundMessage),
        SoundSwitch::Mention => (IconName::AtSign, Key::SettingsSoundMention),
        SoundSwitch::Ring => (IconName::PhoneIncoming, Key::SettingsSoundRing),
        SoundSwitch::Ringback => (IconName::Phone, Key::SettingsSoundRingback),
        SoundSwitch::JoinLeave => (IconName::LogIn, Key::SettingsSoundJoinLeave),
        SoundSwitch::MuteDeafen => (IconName::MicOff, Key::SettingsSoundMuteDeafen),
        SoundSwitch::Talk => (IconName::Mic, Key::VoiceKeyTalk),
        SoundSwitch::Stream => (IconName::Monitor, Key::SettingsSoundStream),
        SoundSwitch::Connection => (IconName::WifiOff, Key::SettingsSoundConnection),
    }
}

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
    alert_focus: Vec<[FocusHandle; 2]>,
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
            alert_focus: ALERTS.iter().map(|_| pair(cx)).collect(),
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

    /// What the system says about our notifications, where it says so.
    fn permission(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let allowed = self.allowed?;
        let t = *Theme::of(cx);
        let (label, color, desc) = if allowed {
            (Key::SettingsPermissionAllowed, t.colors.text_muted, None)
        } else {
            let desc = Text::new(Key::SettingsPermissionBlockedDesc).resolve();
            (Key::SettingsPermissionBlocked, t.colors.red, Some(desc))
        };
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
            .when(!allowed, |d| {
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
        let rows: Vec<AnyElement> = ALERTS
            .iter()
            .zip(&self.alert_focus)
            .filter(|((key, ..), _)| *key != registry::FLASH_TASKBAR || can_flash(cx))
            .map(|(&(key, label, desc), focus)| {
                let me = cx.entity().downgrade();
                let set: SetSegment = Rc::new(move |i, _, cx| {
                    me.update(cx, |this, cx| {
                        this.set(key, SettingValue::Bool(i == 0), cx);
                    })
                    .ok();
                });
                let chosen = usize::from(!self.is_on(key));
                let control =
                    pages::segments(short(key), ON_OFF, focus, chosen, true, set, window, cx);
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

    fn sounds(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let percent = self.volume.value(cx).to_string();
        let volume = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .debug_selector(|| "settings-sound-volume".into())
                    .w(px(180.))
                    .child(self.volume.render()),
            )
            .child(
                div()
                    .w(px(40.))
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(
                        Text::new(Key::SettingsPercent)
                            .arg("percent", percent)
                            .resolve(),
                    ),
            );
        let style = self.actions.store().get(registry::SOUND_STYLE);
        let style = style.as_ref().and_then(|v| v.as_text()).unwrap_or_default();
        let chosen = STYLES.iter().position(|(v, _)| *v == style).unwrap_or(0);
        let me = cx.entity().downgrade();
        let set: SetSegment = Rc::new(move |i, _, cx| {
            let Some((value, _)) = STYLES.get(i) else {
                return;
            };
            me.update(cx, |this, cx| {
                let value = SettingValue::Text(Arc::from(*value));
                this.set(registry::SOUND_STYLE, value, cx);
            })
            .ok();
        });
        let styles = pages::segments(
            "sound-style",
            STYLES,
            &self.style_focus,
            chosen,
            true,
            set,
            window,
            cx,
        );
        let tiles: Vec<AnyElement> = SoundSwitch::ALL
            .into_iter()
            .zip(&self.tile_focus)
            .map(|(switch, focus)| self.tile(switch, focus, window, cx))
            .collect();
        let tiles = div()
            .child(row(
                Key::SettingsSoundTiles,
                Some(Text::new(Key::SettingsSoundTilesDesc).resolve()),
                div(),
                cx,
            ))
            .child(
                div()
                    .pb(px(10.))
                    .grid()
                    .grid_cols(3)
                    .gap(px(8.))
                    .children(tiles),
            )
            .into_any_element();
        section(
            Key::SettingsSoundsHeading,
            [
                row(Key::SettingsSoundVolume, None, volume, cx),
                row(Key::SettingsSoundStyle, None, styles, cx),
                tiles,
            ],
            cx,
        )
    }

    fn tile(
        &self,
        switch: SoundSwitch,
        [tile, arrow]: &[FocusHandle; 2],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = self.is_on(switch.key());
        let playing = self.previewing() == Some(switch);
        let (picture, label) = tile_look(switch);
        let name = short(switch.key());
        let id = SharedString::from(format!("settings-{name}"));
        let play_id = SharedString::from(format!("settings-{name}-play"));
        let (sel, play_sel) = (id.to_string(), play_id.to_string());
        let flip = move |this: &mut Self, cx: &mut Context<Self>| {
            let on = this.is_on(switch.key());
            this.set(switch.key(), SettingValue::Bool(!on), cx);
        };
        let focus = arrow.clone();
        let play = div()
            .id(play_id)
            .debug_selector(move || play_sel.clone())
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if arrow.is_focused(window) {
                c.focus_ring
            } else {
                gpui::transparent_black()
            })
            .text_color(c.text_muted)
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .track_focus(arrow)
            .tooltip(tooltip(
                Text::new(if playing {
                    Key::SettingsSoundStop
                } else {
                    Key::SettingsSoundPlay
                })
                .resolve(),
            ))
            // The tile under it must not take the press.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&focus, cx);
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_preview(switch, cx);
            }))
            .child(
                icon(if playing {
                    IconName::Square
                } else {
                    IconName::Play
                })
                .size(px(14.)),
            );
        div()
            .id(id)
            .debug_selector(move || sel.clone())
            .h(px(38.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if tile.is_focused(window) {
                c.focus_ring
            } else if on {
                c.accent
            } else {
                c.border
            })
            .bg(c.bg_tertiary)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .track_focus(tile)
            .on_click(cx.listener(move |this, _, _, cx| flip(this, cx)))
            .child(
                div()
                    .flex_none()
                    .text_color(if on { c.accent } else { c.text_muted })
                    .child(icon(picture).size(px(16.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if on { c.text_normal } else { c.text_muted })
                    .child(marked(Text::new(label).resolve(), cx)),
            )
            .child(play)
            .child(div().size(px(16.)).flex_none().when(on, |d| {
                d.text_color(c.accent)
                    .child(icon(IconName::Check).size(px(16.)))
            }))
            .into_any_element()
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
    use super::*;

    #[test]
    fn every_control_is_found_by_the_search() {
        let found = |key: &str| SEARCH_LABELS.iter().any(|s| s.key == key);
        assert!(ALERTS.iter().all(|(k, ..)| found(k)));
        assert!(SoundSwitch::ALL.iter().all(|s| found(s.key())));
        assert!(found(registry::NOTIFICATION_LEVEL));
        assert!(found(registry::SOUND_VOLUME) && found(registry::SOUND_STYLE));
    }
}
