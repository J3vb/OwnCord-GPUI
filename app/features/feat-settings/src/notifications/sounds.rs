//! The app's sounds (UI-37): how loud, which set, and per group a main
//! switch over the tiles of its sounds. A sound plays when both its tile and
//! the main switch are on; the arrow of a tile plays it either way.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::sounds::{SoundGroup, SoundSwitch};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, focus_ring};

use super::{NotificationsPage, short};
use crate::controls::{SetSwitch, on_off};
use crate::narrow::tight;
use crate::pages::{self, SetSegment, row, section};
use crate::search::marked;

/// How the tiles of a group look while its main switch is off.
const OFF_OPACITY: f32 = 0.5;

/// The sound styles: setting value and label.
const STYLES: &[(&str, Key)] = &[
    ("modern", Key::SettingsSoundModern),
    ("classic", Key::SettingsSoundClassic),
];

/// The label and description of a group's main switch.
fn group_text(group: SoundGroup) -> (Key, Key) {
    match group {
        SoundGroup::Messages => (Key::SettingsSoundsMessages, Key::SettingsSoundsMessagesDesc),
        SoundGroup::Calls => (Key::SettingsSoundsCalls, Key::SettingsSoundsCallsDesc),
        SoundGroup::Voice => (Key::SettingsSoundsVoice, Key::SettingsSoundsVoiceDesc),
    }
}

/// A tile's icon and name.
pub(super) fn tile_look(switch: SoundSwitch) -> (IconName, Key) {
    match switch {
        SoundSwitch::Message => (IconName::MessageSquare, Key::SettingsSoundMessage),
        SoundSwitch::Mention => (IconName::AtSign, Key::SettingsSoundMention),
        SoundSwitch::Ring => (IconName::PhoneIncoming, Key::SettingsSoundRing),
        SoundSwitch::Ringback => (IconName::Phone, Key::SettingsSoundRingback),
        SoundSwitch::JoinLeave => (IconName::LogIn, Key::SettingsSoundJoinLeave),
        SoundSwitch::MuteDeafen => (IconName::MicOff, Key::SettingsSoundMuteDeafen),
        SoundSwitch::Talk => (IconName::Mic, Key::SettingsSoundTalk),
        SoundSwitch::Stream => (IconName::Monitor, Key::SettingsSoundStream),
        SoundSwitch::Connection => (IconName::WifiOff, Key::SettingsSoundConnection),
    }
}

/// What a tile says when the mouse rests on it.
pub(super) fn tile_desc(switch: SoundSwitch) -> Key {
    match switch {
        SoundSwitch::Message => Key::SettingsSoundMessageDesc,
        SoundSwitch::Mention => Key::SettingsSoundMentionDesc,
        SoundSwitch::Ring => Key::SettingsSoundRingDesc,
        SoundSwitch::Ringback => Key::SettingsSoundRingbackDesc,
        SoundSwitch::JoinLeave => Key::SettingsSoundJoinLeaveDesc,
        SoundSwitch::MuteDeafen => Key::SettingsSoundMuteDeafenDesc,
        SoundSwitch::Talk => Key::SettingsSoundTalkDesc,
        SoundSwitch::Stream => Key::SettingsSoundStreamDesc,
        SoundSwitch::Connection => Key::SettingsSoundConnectionDesc,
    }
}

impl NotificationsPage {
    pub(super) fn sounds(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
                        Text::new(Key::SettingPercent)
                            .arg("value", percent)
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
                // The styles only differ by how they sound.
                this.stop_preview(cx);
                this.play_from(SoundSwitch::Message, 0, cx);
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
        let groups = SoundGroup::ALL.map(|group| self.group(group, window, cx));
        let about = |key| Some(Text::new(key).resolve());
        let rows = [
            row(
                Key::SettingsSoundVolume,
                about(Key::SettingsSoundVolumeDesc),
                volume,
                cx,
            ),
            row(
                Key::SettingsSoundStyle,
                about(Key::SettingsSoundStyleDesc),
                styles,
                cx,
            ),
        ];
        section(
            Key::SettingsSoundsHeading,
            rows.into_iter().chain(groups),
            cx,
        )
    }

    /// A group's main switch and the tiles of its sounds.
    fn group(&self, group: SoundGroup, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (label, desc) = group_text(group);
        let on = self.is_on(group.key());
        let set: SetSwitch<Self> = Rc::new(move |this, on, cx| {
            this.set(group.key(), SettingValue::Bool(on), cx);
        });
        let main = on_off(short(group.key()), on, true, set, cx);
        let tiles: Vec<AnyElement> = SoundSwitch::ALL
            .into_iter()
            .zip(&self.tile_focus)
            .filter(|(switch, _)| switch.group() == group)
            .map(|(switch, focus)| self.tile(switch, focus, window, cx))
            .collect();
        div()
            .child(row(label, Some(Text::new(desc).resolve()), main, cx))
            .child(
                div()
                    .pb(px(10.))
                    .grid()
                    .grid_cols(if tight(cx) { 1 } else { 3 })
                    .gap(px(8.))
                    // They keep their own choice for when it goes on again.
                    .when(!on, |d| d.opacity(OFF_OPACITY))
                    .children(tiles),
            )
            .into_any_element()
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
        let (picture, label) = tile_look(switch);
        let name = short(switch.key());
        let id = SharedString::from(format!("settings-{name}"));
        let sel = id.to_string();
        let flip = move |this: &mut Self, cx: &mut Context<Self>| {
            let on = this.is_on(switch.key());
            this.set(switch.key(), SettingValue::Bool(!on), cx);
        };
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
            // An edge in the accent can be the colour of the ring.
            .when(tile.is_focused(window), |d| d.shadow(focus_ring(cx)))
            .bg(c.bg_tertiary)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .track_focus(tile)
            .on_click(cx.listener(move |this, _, _, cx| flip(this, cx)))
            .tooltip(tooltip(Text::new(tile_desc(switch)).resolve()))
            .child(
                div()
                    .flex_none()
                    .text_color(if on { c.accent_text } else { c.text_muted })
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
            .child(self.play_button(switch, arrow, window, cx))
            .child(div().size(px(16.)).flex_none().when(on, |d| {
                d.text_color(c.accent_text)
                    .child(icon(IconName::Check).size(px(16.)))
            }))
            .into_any_element()
    }
}
