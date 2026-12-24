//! A tile over the whole screen (UI-181), with the call's buttons over it
//! while the pointer moves or the keyboard is on them.

use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred,
    div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ScreenShareState, SoundShareState, VideoSource};
use owncord_ui::kit::{FocusTrapElement as _, IconName, icon, on_dark_fill, tooltip};
use owncord_ui::voice::{extra_text, voice_buttons};
use owncord_ui::{Button, ButtonKind, Key, MenuSide, Text, Theme, pressable};
use owncord_viewmodel::{CallExtra, TileKey};

use super::call_view::CallView;
use crate::follow::camera_on;
use crate::view::dock::Look;
use crate::view::tile::dark;
use crate::view::tile_menu::menu_of;

/// How wide a round button is.
const ROUND: f32 = 44.;
/// The space around the buttons in their bar, and between them.
const GAP: f32 = 10.;
/// The bar's distance from the bottom.
const LOW: f32 = 10.;
/// The same in a window that has no room beside it for the name on its left
/// and the volume on its right.
const HIGH: f32 = 46.;
/// Narrower windows have none.
const WIDE: f32 = 880.;

/// The bar's distance from the bottom in a window `width` wide.
fn bottom(width: f32) -> f32 {
    if width < WIDE { HIGH } else { LOW }
}

/// The ground of a button, that under the pointer, and its icon.
fn colors(look: Look, cx: &App) -> (Hsla, Hsla, Hsla) {
    let c = Theme::of(cx).colors;
    match look {
        Look::Plain | Look::Shown => {
            let (fill, over) = on_dark_fill();
            (fill, over, gpui::white())
        }
        Look::On => (c.accent, c.accent_hover, c.on_accent),
        Look::Off | Look::Leave => (c.danger_fill, c.danger_fill_hover, c.on_fill),
    }
}

fn round(
    id: &'static str,
    glyph: IconName,
    hint: Key,
    look: Look,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (fill, over, glyph_color) = colors(look, cx);
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(ROUND))
        .rounded(px(ROUND / 2.))
        .bg(fill)
        .text_color(glyph_color)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(over))
        .tooltip(tooltip(Text::new(hint).resolve()))
        .child(icon(glyph).size(px(18.)))
}

impl CallView {
    /// The tile `on` over the whole screen, on top of the app. The call card
    /// and the toasts are deferred too and come after it.
    pub(super) fn full_layer(
        &self,
        on: VideoSource,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let size = window.viewport_size();
        let key = TileKey::Video(on);
        let low = bottom(size.width.into());
        let bar = (self.controls_shown(key)).then(|| self.full_bar(on, low, cx));
        // The camera's preview and the share card, over the bar.
        let cards = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(low + ROUND + 3. * GAP))
            .flex()
            .justify_center()
            .child(self.above.clone());
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .debug_selector(|| "call-full-screen".into())
                    .occlude()
                    .relative()
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::black())
                    .child(self.tile(key, false, bar, cx))
                    .child(cards)
                    .focus_trap("call-full-screen", &self.layer),
            ),
        )
    }

    /// Ends it, at the top right.
    pub(crate) fn exit_full_screen(&self, on: VideoSource, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        dark(cx)
            .debug_selector(|| "tile-full".into())
            .child(
                Button::new(
                    "full",
                    ButtonKind::Ghost,
                    Text::new(Key::CallMenuExitFullScreen),
                )
                .leading_icon(IconName::Minimize)
                .on_dark(cx)
                .on_click(move |window, cx| {
                    me.update(cx, |v, cx| v.toggle_full_screen(on, window, cx))
                        .ok();
                }),
            )
            .into_any_element()
    }

    /// The call's buttons, `low` over the bottom.
    fn full_bar(&self, on: VideoSource, low: f32, cx: &mut Context<Self>) -> AnyElement {
        let key = TileKey::Video(on);
        let bar = div()
            .id("full-bar")
            .debug_selector(|| "full-bar".into())
            .flex()
            .gap(px(GAP))
            .p(px(GAP))
            .rounded(px(ROUND / 2. + GAP))
            .bg(gpui::black().opacity(0.72))
            // A press on a button is not one on the picture.
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.pointer_moved(key, cx)))
            .children(self.full_sound(cx))
            .children(self.full_shares(cx))
            .child(self.full_more(on, cx))
            .child(
                round(
                    "full-leave",
                    IconName::PhoneOff,
                    Key::VoiceLeave,
                    Look::Leave,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.press_leave(cx))),
            );
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(low))
            .flex()
            .justify_center()
            .child(bar)
            .into_any_element()
    }

    /// The microphone and the sound.
    fn full_sound(&self, cx: &mut Context<Self>) -> [gpui::Stateful<gpui::Div>; 2] {
        let b = voice_buttons(self.models.read(cx).voice.read(cx));
        let look = |off| if off { Look::Off } else { Look::Plain };
        let mic = look(b.mic.icon == IconName::MicOff);
        let ears = look(b.deafen.icon == IconName::HeadphoneOff);
        [
            round("full-mute", b.mic.icon, b.mic.label, mic, cx)
                .when(b.mic.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_mute(cx))),
            round("full-deafen", b.deafen.icon, b.deafen.label, ears, cx)
                .when(b.deafen.disabled, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(|this, _, _, cx| this.press_deafen(cx))),
        ]
    }

    /// What the user shows and plays: camera, screen and music.
    fn full_shares(&self, cx: &mut Context<Self>) -> Vec<gpui::Stateful<gpui::Div>> {
        let voice = self.models.read(cx).voice.read(cx);
        let camera = camera_on(&self.models, cx);
        let screen = voice.screen() != ScreenShareState::Off;
        let music = voice.music() != SoundShareState::Off;
        let button = |id, glyph, what, on| {
            let off = voice.why_off(what);
            let look = if on { Look::On } else { Look::Plain };
            round(id, glyph, extra_text(what, on, off), look, cx)
                .when(off.is_some(), |d| d.opacity(0.5).cursor_default())
        };
        let camera = button("full-camera", IconName::Video, CallExtra::Camera, camera);
        let screen = (self.actions.can_share_screens())
            .then(|| button("full-share", IconName::Monitor, CallExtra::Screen, screen));
        let music = button("full-music", IconName::Music, CallExtra::Music, music);
        let mut all = vec![camera.on_click(cx.listener(|this, _, _, cx| this.press_camera(cx)))];
        all.extend(
            screen.map(|b| {
                b.on_click(cx.listener(|this, _, window, cx| this.press_share(window, cx)))
            }),
        );
        all.push(music.on_click(cx.listener(|this, _, window, cx| this.press_music(window, cx))));
        all
    }

    /// The tile's menu.
    fn full_more(&self, on: VideoSource, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (items, opened) = (cx.entity().downgrade(), cx.entity().downgrade());
        let label = Text::new(Key::ActionMore);
        let more = Button::round_on_dark("full-more", IconName::Ellipsis, label, ROUND, cx);
        div()
            .debug_selector(|| "full-more".into())
            .flex_none()
            .rounded(px(ROUND / 2.))
            .bg(on_dark_fill().0)
            .child(more.with_menu_at(
                MenuSide::Above,
                move |cx| menu_of(&items, on, cx),
                move |open, _, cx| {
                    let key = TileKey::Video(on);
                    opened.update(cx, |v, cx| v.menu_open(key, open, cx)).ok();
                },
            ))
    }
}
