//! The voice panel's switch of strong noise suppression, which the voice
//! settings also have.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/VoiceWidget.ts`
//! (`createNoiseButton`).

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingValue, SettingsStore};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};

/// The button.
pub(crate) struct NoiseButton {
    store: Arc<SettingsStore>,
    _follows: Task<()>,
}

impl NoiseButton {
    pub(crate) fn new(store: Arc<SettingsStore>, cx: &mut App) -> Entity<Self> {
        let mut settings = store.subscribe(SettingGroup::Voice);
        cx.new(|cx: &mut Context<Self>| Self {
            store,
            _follows: cx.spawn(async move |this, cx| {
                while settings.changed().await.is_ok() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }),
        })
    }
}

impl Render for NoiseButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let voice = self.store.group(SettingGroup::Voice);
        // The strong kind is part of noise suppression.
        let usable = voice.bool(registry::NOISE_SUPPRESSION);
        let strong = voice.bool(registry::ENHANCED_SUPPRESSION);
        let store = Arc::clone(&self.store);
        owncord_ui::pressable(div().id("voice-noise"), cx)
            .debug_selector(|| "voice-noise".into())
            .flex_none()
            .p(px(2.))
            .rounded(t.radius.sm)
            .text_color(if usable && strong {
                c.text_positive
            } else {
                c.text_muted
            })
            .tooltip(tooltip(Text::new(Key::VoicePanelNoise).resolve()))
            .map(|d| {
                if !usable {
                    return d.opacity(0.5);
                }
                d.cursor_pointer()
                    .hover(move |s| s.bg(c.bg_active))
                    .on_click(move |_, _, _| {
                        let now = SettingValue::Bool(!strong);
                        // The key is one of the registry's and takes a bool.
                        store.set(registry::ENHANCED_SUPPRESSION, now).ok();
                    })
            })
            .child(icon(IconName::AudioLines).size(px(14.)))
    }
}
