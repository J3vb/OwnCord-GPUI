//! The call view's buttons below the tiles (UI-68).

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::types::{ScreenShareState, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::{
    call_name, extra_text, phase_line, secured_text, tone_color, voice_buttons,
};
use owncord_ui::{Key, Text, Theme, pressable};
use owncord_viewmodel::{CallExtra, PanelPhase, WhyOff};

use super::call_view::CallView;
use crate::follow::{camera_on, set_choice};
use crate::preview::camera_arrow;

/// The height of the call's buttons with the space around them.
pub(crate) const DOCK: f32 = 72.;

/// How a button of the call bar looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Plain,
    /// The microphone or the sound is off.
    Off,
    /// The camera is on.
    On,
    /// The people are shown.
    Shown,
    Leave,
}

/// One button of the call bar: its icon and, with room, its name below.
fn dock_button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    hint: Key,
    look: Look,
    compact: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    let (bg, over, fg, edge): (Hsla, Hsla, Hsla, Hsla) = match look {
        Look::Plain => (c.bg_input, c.bg_active, c.text_normal, c.border),
        Look::Off => (c.bg_input, c.bg_active, c.text_danger, c.border),
        Look::Shown => (c.bg_active, c.bg_active, c.header_primary, c.border_strong),
        Look::On => (c.accent, c.accent_hover, c.on_accent, c.accent),
        Look::Leave => (c.danger_fill, c.danger_fill_hover, c.on_fill, c.danger_fill),
    };
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .w(px(if compact { 42. } else { 64. }))
        .h(px(46.))
        .rounded(t.radius.sm)
        .bg(bg)
        .border_1()
        .border_color(edge)
        .text_color(fg)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .cursor_pointer()
        .hover(move |s| s.bg(over))
        .tooltip(tooltip(Text::new(hint).resolve()))
        .child(icon(glyph).size(px(18.)))
        .when(!compact, |d| {
            d.child(
                div()
                    // The button has a fixed size.
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(Text::new(label).resolve()),
            )
        })
}

impl CallView {
    /// The call's buttons.
    pub(crate) fn dock(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let voice = self.models.read(cx).voice.read(cx);
        let (controls, moderation) = (voice.controls(), voice.moderation());
        let panel = voice.panel(Instant::now());
        let secured = panel.is_some_and(|p| p.secured);
        // Anything but connected is said, as the voice panel does.
        let trouble = panel
            .filter(|p| p.phase != PanelPhase::Connected)
            .map(|p| phase_line(p.phase, p.session, self.models.read(cx), cx));
        let name = call_name(voice);
        let people = self.grid(cx).people().len();
        let strip = self.grid(cx).choices().strip;
        let strip_works = self.strip_works(cx);
        let camera = camera_on(&self.models, cx);
        let sharing = voice.screen() != ScreenShareState::Off;
        let playing = voice.music() != SoundShareState::Off;
        let [no_camera, no_screen, no_music] = CallExtra::ALL.map(|what| voice.why_off(what));
        let compact = self.compact(cx);

        let buttons = voice_buttons(voice);
        let mic_look = if buttons.mic.icon == IconName::MicOff {
            Look::Off
        } else {
            Look::Plain
        };
        let mic_word = if moderation.muted || controls.muted() {
            Key::Unmute
        } else {
            Key::Mute
        };
        let ears_look = if buttons.deafen.icon == IconName::HeadphoneOff {
            Look::Off
        } else {
            Look::Plain
        };
        let ears_word = if moderation.deafened || controls.deafened() {
            Key::Undeafen
        } else {
            Key::Deafen
        };
        let line = {
            let text = Text::new(Key::CallLine)
                .arg("channel", name)
                .arg("count", people.to_string())
                .resolve();
            if secured {
                SharedString::from(format!(
                    "{text} \u{00b7} {}",
                    secured_text(panel.map_or(0, |p| p.not_decrypted))
                        .0
                        .resolve()
                ))
            } else {
                text
            }
        };
        let gap = if compact { t.space.s1 } else { t.space.s2 };
        div()
            .debug_selector(|| "call-dock".into())
            .flex_none()
            .h(px(62.))
            .mx(px(10.))
            .mt(t.space.s2)
            .mb(px(10.))
            .px(gap)
            .flex()
            .items_center()
            .gap(gap)
            .rounded(t.radius.sm)
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(c.border)
            .child(
                dock_button(
                    "call-mute",
                    buttons.mic.icon,
                    mic_word,
                    buttons.mic.label,
                    mic_look,
                    compact,
                    cx,
                )
                .when(buttons.mic.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_mute(cx))),
            )
            .child(
                dock_button(
                    "call-deafen",
                    buttons.deafen.icon,
                    ears_word,
                    buttons.deafen.label,
                    ears_look,
                    compact,
                    cx,
                )
                .when(buttons.deafen.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_deafen(cx))),
            )
            .child(div().w(px(1.)).h(px(30.)).bg(c.border))
            .child(self.camera_button(camera, no_camera, cx))
            .children(
                (self.actions.can_share_screens())
                    .then(|| self.share_button(sharing, no_screen, cx)),
            )
            .child(self.music_button(playing, no_music, cx))
            .when(strip_works, |d| {
                let actions = Rc::clone(&self.actions);
                d.child(
                    dock_button(
                        "call-people",
                        IconName::Users,
                        Key::CallPeople,
                        Key::CallViewStrip,
                        if strip { Look::Shown } else { Look::Plain },
                        compact,
                        cx,
                    )
                    .on_click(move |_, _, _| {
                        set_choice(&actions, registry::CALL_STRIP, !strip);
                    }),
                )
            })
            .child(
                div()
                    .debug_selector(|| "call-line".into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    // The state of the call keeps its room for longer.
                    .child(div().flex_shrink(20.).min_w_0().truncate().child(line))
                    .children(trouble.map(|(text, tone)| {
                        div()
                            .debug_selector(|| "call-phase".into())
                            .min_w_0()
                            .truncate()
                            .text_color(tone_color(tone, cx))
                            .child(text)
                    })),
            )
            .child(
                dock_button(
                    "call-leave",
                    IconName::PhoneOff,
                    Key::CallLeaveShort,
                    Key::VoiceLeave,
                    Look::Leave,
                    compact,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.press_leave(cx))),
            )
            .into_any_element()
    }

    /// The camera button; its arrow lists the cameras.
    fn camera_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Camera, on, off);
        let look = if on { Look::On } else { Look::Plain };
        div()
            .flex_none()
            .relative()
            .when(off.is_some(), |d| d.opacity(0.5))
            .child(
                dock_button(
                    "call-camera",
                    IconName::Video,
                    Key::CallCamera,
                    hint,
                    look,
                    self.compact(cx),
                    cx,
                )
                .when(off.is_some(), |d| d.cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_camera(cx))),
            )
            .child(
                div()
                    .absolute()
                    .top(px(1.))
                    .right(px(1.))
                    .child(camera_arrow(&self.preview)),
            )
            .into_any_element()
    }

    /// The share button: the picker, or the card of what is shared.
    fn share_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Screen, on, off);
        let look = if on { Look::On } else { Look::Plain };
        dock_button(
            "call-screen",
            IconName::Monitor,
            Key::CallScreen,
            hint,
            look,
            self.compact(cx),
            cx,
        )
        .relative()
        .child(self.shares.read(cx).button(self.at).read(cx).mark(cx))
        .when(off.is_some(), |d| d.opacity(0.5).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.press_share(window, cx)))
        .into_any_element()
    }

    /// The music button: the picker, or the end of what is shared.
    fn music_button(&self, on: bool, off: Option<WhyOff>, cx: &mut Context<Self>) -> AnyElement {
        let hint = extra_text(CallExtra::Music, on, off);
        let look = if on { Look::On } else { Look::Plain };
        dock_button(
            "call-music",
            IconName::Music,
            Key::CallMusic,
            hint,
            look,
            self.compact(cx),
            cx,
        )
        .when(off.is_some(), |d| d.opacity(0.5).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.press_music(window, cx)))
        .into_any_element()
    }

    pub(crate) fn press_mute(&self, cx: &mut App) {
        let models = self.models.clone();
        let controls = models.update(cx, |m, cx| m.toggle_mute(Instant::now(), cx));
        for control in controls {
            self.actions.set_voice_control(control, cx);
        }
    }

    pub(crate) fn press_deafen(&self, cx: &mut App) {
        let models = self.models.clone();
        let controls = models.update(cx, |m, cx| m.toggle_deafen(Instant::now(), cx));
        for control in controls {
            self.actions.set_voice_control(control, cx);
        }
    }

    pub(crate) fn press_camera(&self, cx: &mut App) {
        self.preview.update(cx, |p, cx| p.press(self.at, cx));
    }

    pub(crate) fn press_share(&self, window: &mut Window, cx: &mut App) {
        self.shares.update(cx, |s, cx| s.press(self.at, window, cx));
    }

    pub(crate) fn press_music(&self, window: &mut Window, cx: &mut App) {
        self.music.update(cx, |m, cx| m.press(window, cx));
    }

    pub(crate) fn press_leave(&self, cx: &mut App) {
        let place = self.models.read(cx).voice.read(cx).place();
        if let Some((session, _)) = place {
            self.actions.leave(session, cx);
        }
    }
}
