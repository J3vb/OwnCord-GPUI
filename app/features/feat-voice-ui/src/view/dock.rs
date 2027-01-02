//! The call view's buttons below the tiles (UI-221).
//!
//! The look follows J3vb/OwnCord `Client/src/styles/app/deck-stage.css` and
//! `Client/src/features/voice/videoGrid/deckDock.ts` (AGPL-3.0).

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::types::{ScreenShareState, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::{
    call_name, extra_text, joined, phase_line, room_security, room_users, secured_text,
    voice_buttons,
};
use owncord_ui::{Key, Text, Theme, pressable};
use owncord_viewmodel::{CallExtra, PanelPhase};

use super::call_view::CallView;
use super::top_bar::in_use;
use crate::follow::{camera_on, set_choice};
use crate::preview::camera_arrow;

/// The height of the call's buttons with the space around them.
pub(crate) const DOCK: f32 = 68.;
/// The bar itself and the space under it.
const BAR: (f32, f32) = (60., 8.);
/// A button.
const BUTTON: (f32, f32) = (62., 46.);
/// The width of the button that ends the call, and of the camera's arrow.
const LEAVE_W: f32 = 74.;
const ARROW_W: f32 = 24.;

/// How much room the bar has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    Names,
    /// The buttons have only their icon.
    Icons,
    /// Those are smaller and closer together.
    Little,
}

impl Room {
    fn of(width: f32) -> Self {
        match width {
            w if w <= 0. || w >= 640. => Self::Names,
            w if w >= 480. => Self::Icons,
            _ => Self::Little,
        }
    }

    /// The side of a button without its name.
    fn side(self) -> Option<f32> {
        match self {
            Self::Names => None,
            Self::Icons => Some(40.),
            Self::Little => Some(34.),
        }
    }
}

/// How a button of the call bar looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Plain,
    /// The microphone or the sound is off.
    Off,
    /// The camera, a screen or music is on.
    On,
    /// The people are shown.
    Shown,
    Leave,
}

/// What a button of the call bar shows: its icon, its name and what a press
/// does, or why nothing.
struct Face {
    id: &'static str,
    glyph: IconName,
    label: Key,
    hint: Key,
    look: Look,
    /// It takes no press now.
    off: bool,
}

/// One button of the call bar: its icon and, with room, its name below.
fn dock_button(face: Face, room: Room, cx: &App) -> gpui::Stateful<gpui::Div> {
    let Face { id, label, .. } = face;
    let t = Theme::of(cx);
    let c = t.colors;
    let pressed = !matches!(face.look, Look::Plain | Look::Leave);
    let (bg, fg, edge) = match face.look {
        Look::Plain => (c.bg_input, c.text_normal, c.border_control),
        Look::Leave => (c.danger_fill, c.on_fill, c.danger_fill),
        _ => (c.bg_active, c.header_primary, c.border_control),
    };
    let (width, height) = match (room.side(), face.look) {
        (Some(side), _) => (side, side),
        (None, Look::Leave) => (LEAVE_W, BUTTON.1),
        (None, _) => BUTTON,
    };
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .relative()
        .overflow_hidden()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(t.radius.sm)
        .bg(bg)
        .border_1()
        .border_color(edge)
        .text_color(fg)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .tooltip(tooltip(Text::new(face.hint).resolve()))
        .map(|d| match face.off {
            true => d.opacity(0.5).cursor_default(),
            false => d.cursor_pointer(),
        })
        .when(face.look == Look::Leave, |d| {
            d.hover(move |s| s.bg(c.danger_fill_hover))
        })
        .child(icon(face.glyph).size(px(18.)))
        .when(room == Room::Names, |d| {
            d.child(
                div()
                    .text_size(t.text.xxs)
                    .line_height(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(Text::new(label).resolve()),
            )
        })
        .when(pressed, |d| d.child(in_use(cx)))
}

impl CallView {
    /// The room on one line, as "Lounge · 4/8 · Secured"; a call of a server
    /// that is not on the screen has no more than its name and people.
    fn room_line(&self, cx: &App) -> SharedString {
        let m = self.models.read(cx);
        if let Some(info) = m.room_info(cx) {
            let name = SharedString::from(info.name.to_string());
            return joined(&[name, room_users(&info), room_security(&info).0.resolve()]);
        }
        let voice = m.voice.read(cx);
        let people = self.grid(cx).people().len().to_string().into();
        let state = voice.panel(Instant::now()).map(|p| match p.phase {
            PanelPhase::Connected if p.secured => secured_text(p.not_decrypted).0.resolve(),
            phase => phase_line(phase, p.session, m, cx).0,
        });
        let mut parts = vec![call_name(voice), people];
        parts.extend(state);
        joined(&parts)
    }

    /// The call's buttons.
    pub(crate) fn dock(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let room = Room::of(self.width());
        // The gap between the buttons, and the space beside the bar.
        let (gap, beside) = match room {
            Room::Little => (px(4.), px(4.)),
            _ => (t.space.s2, px(12.)),
        };
        let waits = self.models.read(cx).voice.read(cx).panel(Instant::now());
        let waits = waits.is_some_and(|p| p.phase != PanelPhase::Connected || !p.secured);
        let [mute, deafen] = self.sound_buttons(room, cx);
        let leave = Face {
            id: "call-leave",
            glyph: IconName::PhoneOff,
            label: Key::CallLeaveShort,
            hint: Key::CallLeave,
            look: Look::Leave,
            off: false,
        };
        let bar = div()
            .debug_selector(|| "call-dock".into())
            .flex_none()
            .h(px(BAR.0))
            .mx(beside)
            .mb(px(BAR.1))
            .px(gap)
            .flex()
            .items_center()
            .gap(gap)
            .rounded(t.radius.sm)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .child(mute)
            .child(deafen)
            .child(div().flex_none().w(px(1.)).h(px(30.)).bg(c.border))
            .children(self.extra_buttons(room, cx))
            .children(self.people_button(room, cx))
            .child(
                div()
                    .debug_selector(|| "call-line".into())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_center()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    // In little room only what the call waits for.
                    .when(room == Room::Names || waits, |d| {
                        d.child(
                            div()
                                .when(waits, |d| d.debug_selector(|| "call-phase".into()))
                                .truncate()
                                .child(self.room_line(cx)),
                        )
                    }),
            )
            .child(
                dock_button(leave, room, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.press_leave(cx))),
            );
        bar.into_any_element()
    }

    /// The microphone and the sound.
    fn sound_buttons(&self, room: Room, cx: &mut Context<Self>) -> [gpui::Stateful<gpui::Div>; 2] {
        let buttons = voice_buttons(self.models.read(cx).voice.read(cx));
        let look = |off| if off { Look::Off } else { Look::Plain };
        let mute = Face {
            id: "call-mute",
            glyph: buttons.mic.icon,
            label: Key::Mute,
            hint: buttons.mic.label,
            look: look(buttons.mic.icon == IconName::MicOff),
            off: buttons.mic.disabled,
        };
        let deafen = Face {
            id: "call-deafen",
            glyph: buttons.deafen.icon,
            label: Key::Deafen,
            hint: buttons.deafen.label,
            look: look(buttons.deafen.icon == IconName::HeadphoneOff),
            off: buttons.deafen.disabled,
        };
        [
            dock_button(mute, room, cx).on_click(cx.listener(|this, _, _, cx| this.press_mute(cx))),
            dock_button(deafen, room, cx)
                .on_click(cx.listener(|this, _, _, cx| this.press_deafen(cx))),
        ]
    }

    /// What the user sends besides their voice: the camera with its arrow, a
    /// screen and music.
    fn extra_buttons(&self, room: Room, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let voice = self.models.read(cx).voice.read(cx);
        let camera = camera_on(&self.models, cx);
        let sharing = voice.screen() != ScreenShareState::Off;
        let playing = voice.music() != SoundShareState::Off;
        let face = |id, what, on, glyph, label| {
            let why = voice.why_off(what);
            Face {
                id,
                glyph,
                label,
                hint: extra_text(what, on, why),
                look: if on { Look::On } else { Look::Plain },
                off: why.is_some(),
            }
        };
        let camera = face(
            "call-camera",
            CallExtra::Camera,
            camera,
            if camera {
                IconName::CameraOff
            } else {
                IconName::Camera
            },
            Key::CallCamera,
        );
        let (glyph, label) = if sharing {
            (IconName::MonitorOff, Key::CallScreenStop)
        } else {
            (IconName::Monitor, Key::CallScreen)
        };
        let screen = face("call-screen", CallExtra::Screen, sharing, glyph, label);
        let music = face(
            "call-music",
            CallExtra::Music,
            playing,
            IconName::Music,
            Key::CallMusic,
        );
        let arrow = (ARROW_W, room.side().unwrap_or(BUTTON.1));
        let flip = self.preview.read(cx).can_flip(cx).then(|| {
            let face = Face {
                id: "call-camera-flip",
                glyph: IconName::SwitchCamera,
                label: Key::CallCameraFlip,
                hint: Key::CallCameraFlipHint,
                look: Look::Plain,
                off: false,
            };
            let preview = self.preview.clone();
            dock_button(face, room, cx).on_click(move |_, _, cx| preview.read(cx).flip())
        });
        let mut buttons = vec![
            div()
                .flex_none()
                .flex()
                .gap(px(2.))
                .child(
                    dock_button(camera, room, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.press_camera(cx))),
                )
                .child(camera_arrow(&self.preview, arrow, cx))
                .into_any_element(),
        ];
        buttons.extend(flip.map(IntoElement::into_any_element));
        if self.actions.can_share_screens() {
            buttons.push(
                dock_button(screen, room, cx)
                    .child(self.shares.read(cx).button(self.at).read(cx).mark(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.press_share(window, cx)))
                    .into_any_element(),
            );
        }
        buttons.push(
            dock_button(music, room, cx)
                .on_click(cx.listener(|this, _, window, cx| this.press_music(window, cx)))
                .into_any_element(),
        );
        buttons
    }

    /// Hides or shows the people without video in one click, while a strip
    /// for them has room.
    fn people_button(
        &self,
        room: Room,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        if !self.strip_works(cx) {
            return None;
        }
        let shown = self.grid(cx).choices().strip;
        let (hint, look) = if shown {
            (Key::CallPeopleHide, Look::Shown)
        } else {
            (Key::CallPeopleShow, Look::Plain)
        };
        let face = Face {
            id: "call-people",
            glyph: IconName::Users,
            label: Key::CallPeople,
            hint,
            look,
            off: false,
        };
        let actions = Rc::clone(&self.actions);
        let button = dock_button(face, room, cx);
        Some(button.on_click(move |_, _, _| {
            set_choice(&actions, registry::CALL_STRIP, !shown);
        }))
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
