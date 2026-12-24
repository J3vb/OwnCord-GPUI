//! The camera part of Voice & video (UI-73): which camera, a look at it
//! before anybody else sees it, and how it is sent and shown.
//!
//! The preview is a view of the app's ([`camera_preview`](crate::SettingsActions::camera_preview)):
//! the camera is on while the page holds it, so it goes with the page.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use owncord_client::graphics::CardProblem;
use owncord_client::settings::registry;
use owncord_client::types::DeviceKind;
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme, UserText};
use owncord_viewmodel::SettingsTab;

use crate::SettingsWindow;
use crate::pages::{Setting, row, section};

pub(crate) const DEVICE: Setting = Setting::new(registry::CAMERA_DEVICE, Key::CameraDevice);
pub(crate) const MIRROR: Setting = Setting::noted(
    registry::MIRROR_CAMERA,
    Key::CameraMirror,
    Key::CameraMirrorDesc,
);
/// Its note says what the chosen quality is.
pub(crate) const QUALITY: Setting = Setting::new(registry::CAMERA_QUALITY, Key::CameraQuality);
pub(crate) const AUTO_PLAY: Setting = Setting::noted(
    registry::AUTO_PLAY_CAMERAS,
    Key::CameraAutoPlay,
    Key::CameraAutoPlayDesc,
);
pub(crate) const FORMAT: Setting = Setting::noted(
    registry::VIDEO_FORMAT,
    Key::VideoFormat,
    Key::VideoFormatDesc,
);
/// Its note says what became of the pick.
pub(crate) const CARD: Setting = Setting::new(registry::GRAPHICS_CARD, Key::GraphicsCard);

/// The camera qualities and what each is.
const QUALITIES: &[(&str, Key, Key)] = &[
    ("low", Key::CameraLow, Key::CameraLowDesc),
    ("medium", Key::CameraMedium, Key::CameraMediumDesc),
    ("high", Key::CameraHigh, Key::CameraHighDesc),
    ("source", Key::CameraSource, Key::CameraSourceDesc),
];

const FORMATS: &[(&str, Key)] = &[
    ("auto", Key::SettingAutomatic),
    ("vp8", Key::VideoFormatVp8),
    ("h264", Key::VideoFormatH264),
    ("vp9", Key::VideoFormatVp9),
];

impl SettingsWindow {
    /// The preview's button is pressed.
    pub fn toggle_camera_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.camera_preview = match self.camera_preview.take() {
            Some(_) => None,
            None => Some(self.actions.camera_preview(window, cx)),
        };
        cx.notify();
    }

    /// The camera goes off with its page.
    pub(crate) fn follow_camera(&mut self, cx: &Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::VoiceVideo) {
            self.camera_preview = None;
        }
    }

    pub(crate) fn reload_cards(&mut self, cx: &mut Context<Self>) {
        let (read, problem) = self.actions.graphics_cards(cx);
        self.cards.1 = problem;
        cx.spawn(async move |this, cx| {
            let cards = read.await;
            this.update(cx, |s, cx| {
                s.cards.0 = cards;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Picks a graphics card by its id; empty for the system's choice.
    pub fn pick_card(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_text(registry::GRAPHICS_CARD, id, cx);
    }

    /// The card the settings name, while it is in this PC.
    pub fn card_label(&self) -> SharedString {
        let id = self.text_setting(registry::GRAPHICS_CARD);
        match self.cards.0.iter().find(|c| c.id == id) {
            Some(card) => UserText::new(card.name.clone()).0,
            None => Text::new(Key::GraphicsCardAuto).resolve(),
        }
    }

    /// Which card the app draws with, where there is a choice.
    fn card_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.cards.0.is_empty() {
            return None;
        }
        let me = cx.entity().downgrade();
        let pick = |id: String| {
            let me = me.clone();
            move |_: &mut Window, cx: &mut App| {
                me.update(cx, |s, cx| s.pick_card(&id, cx)).ok();
            }
        };
        let auto = MenuItem::new(Text::new(Key::GraphicsCardAuto), pick(String::new()));
        let cards = (self.cards.0.iter())
            .map(|c| MenuItem::user(UserText::new(c.name.clone()), pick(c.id.clone())));
        let picker = Button::user(
            "settings-graphics-card",
            ButtonKind::Secondary,
            UserText::new(self.card_label()),
        )
        .caret()
        .with_menu(std::iter::once(auto).chain(cards).collect());
        Some(row(
            CARD.label,
            Some(Text::new(self.card_note()).resolve()),
            div()
                .debug_selector(|| "settings-graphics-card".into())
                .max_w(px(320.))
                .child(picker),
            cx,
        ))
    }

    /// What the page says about the card: what became of the pick, until
    /// the user makes another one.
    pub fn card_note(&self) -> Key {
        let id = self.text_setting(registry::GRAPHICS_CARD);
        let known = self.cards.0.iter().any(|c| c.id == id);
        match self.cards.1 {
            Some(CardProblem::Failed) if id.is_empty() => Key::GraphicsCardFailed,
            Some(CardProblem::Missing) if !known && !id.is_empty() => Key::GraphicsCardMissing,
            _ => Key::GraphicsCardDesc,
        }
    }

    fn camera_preview_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let label = match self.camera_preview {
            Some(_) => Key::CameraStopPreview,
            None => Key::CameraPreview,
        };
        let picture = match &self.camera_preview {
            Some(view) => view.clone().into_any_element(),
            None => Text::new(Key::CameraOff).resolve().into_any_element(),
        };
        div()
            .py(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(t.space.s4)
            .child(
                div()
                    .debug_selector(|| "settings-camera-preview".into())
                    .flex_none()
                    .w(px(214.))
                    .h(px(120.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(t.radius.md)
                    .border_1()
                    .border_color(c.border)
                    .bg(c.bg_tertiary)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(picture),
            )
            .child(
                div()
                    .debug_selector(|| "settings-camera-preview-button".into())
                    .child(
                        Button::new(
                            "settings-camera-preview-button",
                            ButtonKind::Secondary,
                            Text::new(label),
                        )
                        .on_click(move |window, cx| {
                            me.update(cx, |s, cx| s.toggle_camera_preview(window, cx))
                                .ok();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// The Camera section.
    pub(crate) fn camera_section(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let options: Vec<(&'static str, Key)> =
            QUALITIES.iter().map(|(v, name, _)| (*v, *name)).collect();
        let chosen = self.text_setting(registry::CAMERA_QUALITY);
        let about = QUALITIES
            .iter()
            .find(|q| q.0 == chosen)
            .map_or(Key::CameraMediumDesc, |q| q.2);
        let device = self.device_picker(DeviceKind::Camera, cx);
        let preview = self.camera_preview_row(cx);
        let mirror = self.switch(registry::MIRROR_CAMERA, window, cx);
        let quality = self.choice(registry::CAMERA_QUALITY, &options, window, cx);
        let play = self.switch(registry::AUTO_PLAY_CAMERAS, window, cx);
        let format = self.choice(registry::VIDEO_FORMAT, FORMATS, window, cx);
        section(
            Key::CameraHeading,
            [
                DEVICE.row(device, cx),
                preview,
                MIRROR.row(mirror, cx),
                row(QUALITY.label, Some(Text::new(about).resolve()), quality, cx),
                AUTO_PLAY.row(play, cx),
                FORMAT.row(format, cx),
            ]
            .into_iter()
            .chain(self.card_row(cx)),
            cx,
        )
    }
}
